pub use crate::surface::SurfaceProgram;
mod query;
use crate::LangResult;
use sha2::{Digest, Sha256};
// Compatibility re-exports: the parser no longer owns executable IR types.
pub use crate::core::{
    Action, ActionKind, BindingDecl, Expr, Function, Program, Rewrite, Statement, Type,
};

#[derive(Clone, Debug)]
struct Token {
    text: String,
    offset: usize,
}

fn lex(source: &str) -> LangResult<Vec<Token>> {
    let b = source.as_bytes();
    let mut p = 0;
    let mut ts = Vec::new();
    while p < b.len() {
        if b[p].is_ascii_whitespace() {
            p += 1;
            continue;
        }
        if source[p..].starts_with("//") {
            while p < b.len() && b[p] != b'\n' {
                p += 1;
            }
            continue;
        }
        if source[p..].starts_with("/*") {
            let end = source[p + 2..]
                .find("*/")
                .ok_or_else(|| format!("unclosed comment at byte {p}"))?;
            p += end + 4;
            continue;
        }
        if ts.len() >= MAX_SOURCE_TOKENS {
            return Err(format!("source token limit at byte {p}"));
        }
        let start = p;
        if b[p] == b'"' {
            p += 1;
            let mut closed = false;
            while p < b.len() {
                if b[p] == b'\\' {
                    p += 2;
                } else if b[p] == b'"' {
                    p += 1;
                    closed = true;
                    break;
                } else {
                    p += 1;
                }
            }
            if !closed {
                return Err(format!("unclosed string at byte {start}"));
            }
        } else if b[p].is_ascii_alphabetic() || b[p] == b'_' {
            p += 1;
            while p < b.len() && (b[p].is_ascii_alphanumeric() || b[p] == b'_') {
                p += 1;
            }
        } else if b[p].is_ascii_digit() {
            p += 1;
            while p < b.len() && (b[p].is_ascii_alphanumeric() || b[p] == b'_') {
                p += 1;
            }
            if !source[start..p].starts_with("0x") {
                if p + 1 < b.len() && b[p] == b'.' && b[p + 1].is_ascii_digit() {
                    p += 1;
                    while p < b.len() && (b[p].is_ascii_digit() || b[p] == b'_') {
                        p += 1;
                    }
                }
                if p < b.len() && (b[p] == b'e' || b[p] == b'E') {
                    p += 1;
                    if p < b.len() && (b[p] == b'+' || b[p] == b'-') {
                        p += 1;
                    }
                    while p < b.len() && b[p].is_ascii_digit() {
                        p += 1;
                    }
                }
                // An exponent immediately following integer digits was consumed
                // above; its sign/digits still belong to this numeric token.
                if p > start && (b[p - 1] == b'e' || b[p - 1] == b'E') {
                    if p < b.len() && (b[p] == b'+' || b[p] == b'-') {
                        p += 1;
                    }
                    while p < b.len() && b[p].is_ascii_digit() {
                        p += 1;
                    }
                }
                if p + 3 <= b.len() && source[p..].starts_with("f64") { p += 3; }
            }
        } else if ["->", "=>", "==", "!=", "<=", ">=", "&&", "||", ".."]
            .iter()
            .any(|s| source[p..].starts_with(s))
        {
            p += 2;
        } else if b";:,.(){}[]<>+-*/!=?&|^~".contains(&b[p]) {
            p += 1;
        } else {
            return Err(format!("unsupported character at byte {p}"));
        }
        ts.push(Token {
            text: source[start..p].into(),
            offset: start,
        });
        if ts
            .last()
            .is_some_and(|t| !t.text.starts_with('"') && t.text.len() > 128)
        {
            return Err(format!("token length limit at byte {start}"));
        }
    }
    ts.push(Token {
        text: "<eof>".into(),
        offset: p,
    });
    Ok(ts)
}

struct LoopExit {
    record: String,
    retired: Expr,
}

struct LoopBody {
    seed: Expr,
    stop: Option<Expr>,
    step: Expr,
    record: String,
    returning: bool,
    acc: String,
    index: String,
}

/// Linked declaration types available while building the control flow of a
/// module. These are hints for unannotated locals, never checked expressions.
/// Generic declarations wait for normal elaboration and instantiation.
#[derive(Default)]
pub struct InitializerTypes {
    records: std::collections::BTreeMap<String, Vec<(String, Type)>>,
    results: std::collections::BTreeMap<String, Type>,
}

impl InitializerTypes {
    pub fn include(&mut self, surface: &SurfaceProgram) {
        let program = &surface.program;
        for (name, fields) in &program.records {
            if !surface.parameters.contains_key(name) {
                self.records.insert(name.clone(), fields.clone());
            }
        }
        let functions = program.functions.iter().map(|f| (&f.name, &f.result));
        let actions = program.actions.iter().map(|a| (&a.name, &a.result));
        for (name, result) in functions.chain(actions) {
            if !surface.parameters.contains_key(name) && *result != Type::Unknown {
                self.results.insert(name.clone(), result.clone());
            }
        }
    }
}

struct Parser<'a> {
    imports: Option<&'a InitializerTypes>,
    function_result: Option<Type>,
    // Hygienic binders whose value is the optional function answer. They must
    // dispatch the enclosing continuation, not introduce a source variable.
    loop_exits: std::collections::BTreeSet<String>,
    ts: Vec<Token>,
    // The only token edit during parsing splits >=. Identifiers and their
    // positions are stable, so generated spellings can share one index.
    generated_candidates: std::cell::OnceCell<Vec<usize>>,
    probe: Option<Box<Probe>>,
    written: Option<Box<crate::origins::Written>>,
    at: usize,
    depth: usize,
    records: std::collections::BTreeSet<String>,
    fresh: usize,
    aliases: std::collections::BTreeMap<String, Type>,
    parameters: std::collections::BTreeMap<String, Vec<String>>,
    applications: std::collections::BTreeMap<String, (String, Vec<Type>)>,
    application_prefix: String,
    mutables: std::collections::BTreeMap<String, Type>,
    assignments: std::collections::BTreeMap<String, String>,
    generated_records: std::collections::BTreeMap<String, Vec<(String, Type)>>,
    generic_scope: Vec<String>,
    pure: bool,
    state_names: std::collections::BTreeSet<String>,
    callback_types: std::collections::BTreeMap<String, (Type, Type)>,
    payload_enums: std::collections::BTreeMap<String, Vec<String>>,
    matches: std::collections::BTreeMap<String, Vec<(String, String, Vec<String>)>>,
    constant_parameters: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    constant_scope: std::collections::BTreeSet<String>,
    /// External law sources accept `law` declarations; executable ones never do.
    law_mode: bool,
    laws: Vec<crate::law_syntax::LawDecl>,
    holes: Vec<crate::holes::HoleSpec>,
    hole_guards: std::collections::BTreeMap<String, Expr>,
    objectives: Vec<String>,
    effects: Vec<crate::tasks::EffectSpec>,
    tasks: Vec<crate::tasks::TaskSpec>,
}
impl Parser<'_> {
    // Precedence parsing builds left-associated and postfix chains in a loop,
    // so parser call depth alone does not bound the resulting AST. Check each
    // partial expression before extending it again; even an error then drops
    // only a bounded tree. This walk itself uses an explicit stack.
    fn bounded_expression(&self, expression: &Expr) -> LangResult<()> {
        let mut pending = vec![(expression, 0usize)];
        let mut nodes = 0usize;
        let mut bytes = 0usize;
        while let Some((e, depth)) = pending.pop() {
            nodes += 1;
            bytes = bytes.saturating_add(expression_weight(e));
            if nodes > 100_000 || bytes > 16_000_000 {
                return Err(self.err("expression elaboration size limit exceeded"));
            }
            if depth > crate::nesting::limit(crate::surface::MAX_ELABORATION_DEPTH) {
                return Err(self.err("expression tree nesting limit exceeded"));
            }
            let next = depth + 1;
            match e {
                Expr::Neg(a) | Expr::Lambda(_, a) | Expr::Field(a, _) | Expr::Try(a) => {
                    pending.push((a, next));
                }
                Expr::Binary(_, a, b) | Expr::Let(_, _, a, b) => {
                    pending.extend([(a.as_ref(), next), (b.as_ref(), next)]);
                }
                Expr::Call(_, args) => pending.extend(args.iter().map(|a| (a, next))),
                Expr::Method(receiver, _, args) => {
                    pending.push((receiver, next));
                    pending.extend(args.iter().map(|a| (a, next)));
                }
                Expr::Record(_, fields) => pending.extend(fields.iter().map(|(_, a)| (a, next))),
                _ => (),
            }
        }
        Ok(())
    }
    fn peek(&self) -> &str {
        &self.ts[self.at].text
    }
    fn err(&self, s: &str) -> String {
        format!(
            "{s} at byte {} (found '{}')",
            self.ts[self.at].offset,
            self.peek()
        )
    }
    fn take(&mut self) -> String {
        let s = self.peek().to_owned();
        if self.at + 1 < self.ts.len() {
            self.at += 1;
        }
        s
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.peek() == s {
            self.take();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, s: &str) -> LangResult<()> {
        // A type's closing bracket followed immediately by an initializer is
        // punctuation, not an expression comparison.
        if s == ">" && self.peek() == ">=" {
            self.ts[self.at].text = "=".into();
            self.ts[self.at].offset += 1;
            return Ok(());
        }
        if self.eat(s) {
            Ok(())
        } else {
            Err(self.err(&format!("expected '{s}'")))
        }
    }
    fn name(&mut self) -> LangResult<String> {
        let s = self.peek();
        if s.as_bytes()
            .first()
            .is_some_and(|x| x.is_ascii_alphabetic() || *x == b'_')
        {
            Ok(self.take())
        } else {
            Err(self.err("expected identifier"))
        }
    }
    fn ty(&mut self) -> LangResult<Type> {
        self.depth += 1;
        if self.depth > crate::nesting::limit(128) {
            return Err(self.err("type nesting limit exceeded"));
        }
        let result = match self.take().as_str() {
            s if s.bytes().all(|c| c.is_ascii_digit()) => {
                let n = s
                    .parse::<u32>()
                    .map_err(|_| "constant type argument outside u32")?;
                Ok(Type::Named(format!("__ink_constant_{n}")))
            }
            "fn" => {
                self.expect("(")?;
                let input = self.ty()?;
                // Multi-argument signatures use existing curried callback types.
                let mut rest = vec![];
                while self.eat(",") {
                    rest.push(self.ty()?);
                }
                self.expect(")")?;
                self.expect("->")?;
                let mut output = self.ty()?;
                for later in rest.into_iter().rev() {
                    let name = format!(
                        "__ink_callback_type_{}_{}",
                        self.application_prefix, self.fresh
                    );
                    self.fresh += 1;
                    self.callback_types.insert(name.clone(), (later, output));
                    output = Type::Named(name);
                }
                let name = format!(
                    "__ink_callback_type_{}_{}",
                    self.application_prefix, self.fresh
                );
                self.fresh += 1;
                self.callback_types.insert(name.clone(), (input, output));
                Ok(Type::Named(name))
            }
            "u64" => Ok(Type::U64),
            "u32" => Ok(Type::U32),
            "i32" => Ok(Type::I32),
            "f32" => Ok(Type::F32),
            "f64" => Ok(self.aliases.get("f64").cloned().unwrap_or_else(||if self.records.contains("f64"){Type::Named("f64".into())}else{Type::F64})),
            // A plain record can share a spelling with a type constructor.
            // Angle brackets still select the built-in generic type.
            name @ ("Vec2" | "Vec3" | "Vec4" | "List" | "Buffer" | "Option" | "Result" | "Map" | "Table")
                if self.peek() != "<" && self.records.contains(name) =>
            {
                Ok(Type::Named(name.into()))
            }
            kind @ ("Vec2" | "Vec3" | "Vec4") => {
                self.expect("<")?;
                let t = self.ty()?;
                self.expect(">")?;
                Ok(Type::Vector(Box::new(t), kind.as_bytes()[3] - b'0'))
            }
            "Int" => Ok(Type::Int),
            "Unit" => Ok(Type::Unit),
            "String" => Ok(Type::String),
            "Bool" => Ok(Type::Bool),
            kind @ ("List" | "Buffer" | "Option") => {
                self.expect("<")?;
                let t = self.ty()?;
                self.expect(">")?;
                Ok(if kind == "Buffer" {
                    Type::Buffer(Box::new(t))
                } else if kind == "List" {
                    Type::List(Box::new(t))
                } else {
                    Type::Option(Box::new(t))
                })
            }
            kind @ ("Result" | "Map" | "Table") => {
                self.expect("<")?;
                let a = self.ty()?;
                self.expect(",")?;
                let b = self.ty()?;
                self.expect(">")?;
                Ok(if kind == "Map" {
                    Type::Map(Box::new(a), Box::new(b))
                } else if kind == "Result" {
                    Type::Result(Box::new(a), Box::new(b))
                } else {
                    Type::Table(Box::new(a), Box::new(b))
                })
            }
            s if s
                .as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_') =>
            {
                let name = s.to_owned();
                if self.peek() == "<" {
                    let args = self.type_arguments()?;
                    Ok(Type::Named(self.application(name, args)?))
                } else {
                    Ok(Type::Named(name))
                }
            }
            s => Err(format!("invalid type {s}")),
        };
        self.depth -= 1;
        result
    }
    fn params(&mut self) -> LangResult<Vec<(String, Type)>> {
        self.expect("(")?;
        let mut ps = Vec::new();
        if !self.eat(")") {
            loop {
                let n = self.name()?;
                self.expect(":")?;
                let t = self.ty()?;
                ps.push((n, t));
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(ps)
    }
    fn type_arguments(&mut self) -> LangResult<Vec<Type>> {
        self.expect("<")?;
        let mut args = vec![];
        loop {
            if args.len() >= 16 {
                return Err(self.err("generic argument limit exceeded"));
            }
            args.push(self.ty()?);
            if self.peek() == ">" || self.peek() == ">=" {
                self.expect(">")?;
                break;
            }
            self.expect(",")?;
        }
        Ok(args)
    }
    fn type_parameters(&mut self, name: &str) -> LangResult<()> {
        if !self.eat("<") {
            return Ok(());
        }
        let mut vars = vec![];
        let mut constants = std::collections::BTreeSet::new();
        loop {
            if vars.len() >= 16 {
                return Err(self.err("generic parameter limit exceeded"));
            }
            let constant = self.eat("const");
            let n = self.name()?;
            if constant {
                self.expect(":")?;
                self.expect("u32")?;
                constants.insert(n.clone());
            }
            vars.push(n);
            if self.peek() == ">" || self.peek() == ">=" {
                self.expect(">")?;
                break;
            }
            self.expect(",")?;
        }
        if self.parameters.insert(name.into(), vars).is_some() {
            return Err(self.err("duplicate generic declaration"));
        }
        if !constants.is_empty() {
            self.constant_parameters.insert(name.into(), constants);
        }
        Ok(())
    }
    fn generated_name_in_source(&self, name: &str) -> bool {
        debug_assert!(name.starts_with("__ink_"));
        let candidates = self.generated_candidates.get_or_init(|| {
            let mut indices = self
                .ts
                .iter()
                .enumerate()
                .filter_map(|(i, t)| t.text.starts_with("__ink_").then_some(i))
                .collect::<Vec<_>>();
            indices.sort_unstable_by_key(|&i| &self.ts[i].text);
            indices
        });
        candidates
            .binary_search_by(|&i| self.ts[i].text.as_str().cmp(name))
            .is_ok()
    }

    fn application(&mut self, name: String, args: Vec<Type>) -> LangResult<String> {
        if self.applications.len() >= crate::core::MAX_DECLARATIONS {
            return Err(self.err("surface application limit exceeded"));
        }
        let key = format!(
            "__ink_application_{}_{}",
            self.application_prefix,
            self.applications.len()
        );
        if self.generated_name_in_source(&key) {
            return Err(self.err("generated application name collision"));
        }
        self.applications.insert(key.clone(), (name, args));
        Ok(key)
    }
    fn applied_expression(&self) -> bool {
        if self.peek() != "<" {
            return false;
        }
        let mut nesting = 0;
        for (i, token) in self.ts[self.at..].iter().take(128).enumerate() {
            match token.text.as_str() {
                "<" => nesting += 1,
                ">" => {
                    nesting -= 1;
                    if nesting == 0 {
                        return self
                            .ts
                            .get(self.at + i + 1)
                            .is_some_and(|t| t.text == "(" || t.text == "{" || t.text == ".");
                    }
                }
                s if s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') || s == "," => (),
                _ => return false,
            }
        }
        false
    }
    fn args(&mut self) -> LangResult<Vec<Expr>> {
        self.expect("(")?;
        let mut xs = Vec::new();
        if !self.eat(")") {
            loop {
                xs.push(self.expr(0)?);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(xs)
    }
    fn expr(&mut self, min: u8) -> LangResult<Expr> {
        let begin = self.at;
        self.depth += 1;
        // The core counts expression edges from zero. Here the function
        // block and the root expression have already taken two frames.
        if self.depth > crate::nesting::limit(crate::core::MAX_EXPRESSION_DEPTH + 2) {
            return Err(self.err("expression nesting limit exceeded"));
        }
        let mut lhs = if self.ordered_query_start() {
            self.ordered_query()?
        } else if self.peek() == "exists" && self.ts.get(self.at + 1).is_some_and(|t| t.text == "{") {
            self.take();
            self.query_expression(None)?
        } else if self.peek() == "learn"
            && self.ts.get(self.at + 2).is_some_and(|t| t.text == "(")
        {
            self.learn_hole()?
        } else if self.eat("match") {
            self.match_expression()?
        } else if self.eat("~") {
            Expr::Call("word_not".into(), vec![self.expr(11)?])
        } else if self.eat("!") {
            Expr::Binary(
                "==".into(),
                Box::new(self.expr(11)?),
                Box::new(Expr::Bool(false)),
            )
        } else if self.peek() == "{" {
            self.branch_expression()?
        } else if self.eat("if") {
            self.conditional(Self::branch_expression, None, |condition, yes, no| {
                Expr::Call("choose".into(), vec![condition, yes, no])
            })?
        } else if self.eat("[") {
            let mut items = Vec::new();
            if !self.eat("]") {
                loop {
                    items.push(self.expr(0)?);
                    if self.eat("]") {
                        break;
                    }
                    self.expect(",")?;
                    if self.eat("]") {
                        break;
                    }
                }
            }
            Expr::Call("list".into(), items)
        } else if self.eat("-") {
            Expr::Neg(Box::new(self.expr(11)?))
        } else if self.eat("(") {
            if self.eat(")") {
                Expr::Unit
            } else {
                let e = self.expr(0)?;
                self.expect(")")?;
                e
            }
        } else if self.peek().starts_with('"') {
            Expr::String(
                serde_json::from_str(&self.take()).map_err(|e| format!("invalid string: {e}"))?,
            )
        } else if self.eat("fn") {
            self.expect("(")?;
            let mut names = vec![self.name()?];
            // Multiple parameters elaborate to the same nested pure lambdas
            // in executable code and external laws.
            while self.eat(",") {
                names.push(self.name()?);
            }
            self.expect(")")?;
            self.expect("=>")?;
            let mut body = self.expr(0)?;
            for n in names.into_iter().rev() {
                body = Expr::Lambda(n, Box::new(body));
            }
            body
        } else if self.eat("true") {
            Expr::Bool(true)
        } else if self.eat("false") {
            Expr::Bool(false)
        } else if self.peek().as_bytes()[0].is_ascii_digit() {
            let s = self.take().replace('_', "");
            if let Some(text)=s.strip_suffix("f64").filter(|_|!s.starts_with("0x")) {
                let x=text.parse::<f64>().map_err(|_|format!("invalid f64 literal {s}"))?;
                if !x.is_finite(){return Err(self.err("f64 literal is outside finite range"));}
                Expr::Double(x.to_bits())
            } else if !s.starts_with("0x") && (s.contains('.') || s.contains('e') || s.contains('E')) {
                let x = s
                    .parse::<f32>()
                    .map_err(|_| format!("invalid f32 literal {s}"))?;
                if !x.is_finite() {
                    return Err(self.err("f32 literal is outside finite range"));
                }
                Expr::Float(x.to_bits())
            } else {
                let n = if let Some(h) = s.strip_prefix("0x") {
                    u64::from_str_radix(h, 16)
                } else {
                    s.parse::<u64>()
                }
                .map_err(|_| format!("invalid u64 literal {s}"))?;
                Expr::Num(n)
            }
        } else {
            let base = self.name()?;
            let name = if self.applied_expression() {
                let args = self.type_arguments()?;
                self.application(base.clone(), args)?
            } else {
                base.clone()
            };
            if self.peek() == "{" && self.records.contains(&base) {
                self.expect("{")?;
                let mut fields = Vec::new();
                while !self.eat("}") {
                    let f = if self.eat("..") {
                        if !fields.is_empty() {
                            return Err(self.err("record update base must be first and unique"));
                        }
                        "..".into()
                    } else {
                        let f = self.name()?;
                        self.expect(":")?;
                        f
                    };
                    let value = self.expr(0)?;
                    fields.push((f, value));
                    if self.eat("}") {
                        break;
                    }
                    self.expect(",")?;
                }
                Expr::Record(name, fields)
            } else {
                Expr::Var(name)
            }
        };
        loop {
            self.bounded_expression(&lhs)?;
            if let Some(written) = self.written.as_mut() {
                let callee = matches!(lhs, Expr::Var(_))
                    && self.ts.get(self.at).is_some_and(|t| t.text == "(");
                if !callee && self.at > begin {
                    let last = &self.ts[self.at - 1];
                    written.record(&lhs, self.ts[begin].offset..last.offset + last.text.len(),
                        self.ts[begin].text == "!");
                }
            }
            if let Some(probe) = self.probe.as_mut() {
                // The variable preceding an argument list is the callee's
                // spelling. It will not survive as a separate variable.
                let callee = matches!(lhs, Expr::Var(_))
                    && self.ts.get(self.at).is_some_and(|t| t.text == "(");
                if !callee && lhs == probe.needle && self.at > begin {
                    let last = &self.ts[self.at - 1];
                    let range = self.ts[begin].offset..last.offset + last.text.len();
                    // Nested parentheses around the same expression produce
                    // one mention. Retain its tightest written range.
                    if !probe.ranges.last().is_some_and(|old| {
                        range.start <= old.start && old.end <= range.end
                    }) {
                        probe.ranges.push(range);
                    }
                }
            }
            if self.peek() == "(" {
                let name = if let Expr::Var(n) = lhs {
                    n
                } else {
                    return Err(self.err("only named functions can be called in this milestone"));
                };
                lhs = Expr::Call(name, self.args()?);
                continue;
            }
            if self.eat(".") {
                let m = self.name()?;
                lhs = if self.peek() == "(" {
                    Expr::Method(Box::new(lhs), m, self.args()?)
                } else {
                    Expr::Field(Box::new(lhs), m)
                };
                continue;
            }
            if self.eat("?") {
                lhs = Expr::Try(Box::new(lhs));
                continue;
            }
            let prec = match self.peek() {
                "||" => 1,
                "&&" => 2,
                "|" => 3,
                "^" => 4,
                "&" => 5,
                "==" | "!=" => 6,
                "<" | ">" | "<=" | ">=" => 7,
                "+" | "-" => 9,
                "*" | "/" => 10,
                _ => 0,
            };
            if prec == 0 || prec < min {
                break;
            }
            let op = self.take();
            let rhs = self.expr(prec + 1)?;
            lhs = if ["&", "|", "^"].contains(&op.as_str()) {
                Expr::Call(
                    match op.as_str() {
                        "&" => "word_and",
                        "|" => "word_or",
                        _ => "word_xor",
                    }
                    .into(),
                    vec![lhs, rhs],
                )
            } else {
                Expr::Binary(op, Box::new(lhs), Box::new(rhs))
            };
        }
        self.depth -= 1;
        Ok(lhs)
    }
    fn program(&mut self) -> LangResult<SurfaceProgram> {
        self.expect("module")?;
        let mut p = Program {
            module: self.name()?,
            ..Default::default()
        };
        while self.eat(".") {
            p.module.push('.');
            p.module.push_str(&self.name()?);
        }
        self.expect(";")?;
        let mut abstract_records=std::collections::BTreeMap::new();
        while self.peek() != "<eof>" {
            self.eat("pub");
            let abstract_record=self.eat("abstract");
            let refined = self.eat("refined");
            if refined && self.peek() != "record" { return Err(self.err("refined applies to record declarations")); }
            if abstract_record && self.peek() != "record" { return Err(self.err("abstract applies to record declarations")); }
            let (mut trainable, mut adaptive, mut learn, mut private) = (false, false, false, false);
            while ["trainable", "adaptive", "learn", "private"].contains(&self.peek()) {
                let modifier = self.take();
                let seen = match modifier.as_str() {
                    "trainable" => &mut trainable, "adaptive" => &mut adaptive,
                    "learn" => &mut learn, _ => &mut private,
                };
                if *seen { return Err(self.err("duplicate declaration modifier")); }
                *seen = true;
            }
            if trainable && self.peek() != "state" { return Err(self.err("trainable applies to state declarations")); }
            if adaptive && !["fn", "query"].contains(&self.peek()) { return Err(self.err("adaptive applies to fn or query declarations")); }
            if learn && self.peek() != "change" { return Err(self.err("learn applies to change declarations")); }
            if trainable || adaptive || learn {
                let name = self.ts.get(self.at + 1).ok_or("missing learning declaration name")?.text.clone();
                if trainable { p.contracts.learning.trainable.push(name); }
                else if learn { p.contracts.learning.learn.push(name); }
                else { p.contracts.learning.adaptive.push(name); }
            }
            if private && self.peek() != "state" { return Err(self.err("private applies to state declarations")); }
            if private {
                p.contracts.private_states.push(self.ts.get(self.at + 1).ok_or("missing private state")?.text.clone());
            }
            if self.eat("spec") {
                let kind = match self.take().as_str() {
                    "fn" => None,
                    "change" => Some(ActionKind::Change),
                    "query" => Some(ActionKind::Query),
                    _ => return Err(self.err("spec requires fn, query or change")),
                };
                let name = self.name()?;
                self.type_parameters(&name)?;
                let params = self.params()?;
                self.expect("->")?;
                let result = self.ty()?;
                let (mut reads, mut writes, mut emits) = (vec![],vec![],vec![]);
                while ["reads","writes","emits"].contains(&self.peek()) {
                    let cap = self.take(); self.expect("(")?;
                    let mut ns = vec![];
                    if !self.eat(")") { loop { ns.push(self.name()?); if self.eat(")") { break; } self.expect(",")?; } }
                    match cap.as_str() { "reads" => reads.extend(ns), "writes" => writes.extend(ns), _ => emits.extend(ns) }
                }
                self.pure = kind.is_none();
                let (mut requires, mut ensures) = (vec![], vec![]);
                while ["requires","ensures","approximates"].contains(&self.peek()) {
                    if self.eat("approximates") {
                        let reference = self.expr(0)?;
                        self.expect("within")?;
                        let metric = self.take();
                        let (budget, denominator) = if metric == "relative" {
                            self.expect("(")?;
                            let numerator = self.expr(0)?;
                            self.expect(",")?;
                            let denominator = self.expr(0)?;
                            self.expect(")")?;
                            (numerator, Some(denominator))
                        } else { (self.expr(0)?, None) };
                        self.expect(";")?;
                        let names = [self.fresh_name(), self.fresh_name(), self.fresh_name(), self.fresh_name()];
                        ensures.push(if let Some(denominator) = denominator {
                            crate::approximation::relative(&result, reference, budget, denominator, names)?
                        } else { crate::approximation::predicate(&result, reference, &metric, budget, names)? });
                        if requires.len()+ensures.len()>64 { return Err(self.err("specification clause limit")); }
                        continue;
                    }
                    let pre = self.take() == "requires";
                    let predicate = self.expr(0)?; self.expect(";")?;
                    if pre { requires.push(predicate); } else { ensures.push(predicate); }
                    if requires.len()+ensures.len()>64 { return Err(self.err("specification clause limit")); }
                }
                self.eat(";");
                p.contracts.specifications.push(crate::contracts::Specification { name, kind, params, result, reads,writes,emits,requires,ensures });
            } else if self.eat("implementation") {
                let name = self.name()?; self.expect("for")?; let specification = self.name()?;
                self.mutables.clear();
                self.pure = p.contracts.specifications.iter().find(|s|s.name==specification).is_some_and(|s|s.kind.is_none());
                let inputs = p.contracts.specifications.iter()
                    .find(|s| s.name == specification)
                    .map(|s| s.params.as_slice()).unwrap_or_default();
                let body = self.function_block(&p, inputs)?;
                p.contracts.implementations.push(crate::contracts::Implementation { name, specification, body });
            } else if self.eat("invariant") {
                p.contracts.invariants.push(self.expr(0)?); self.expect(";")?;
            } else if self.task_declaration()? {
            } else if self.eat("fn") || self.objective_declaration() {
                let objective = self.ts.get(self.at.wrapping_sub(1)).is_some_and(|t| t.text == "objective");
                let name = self.name()?;
                if objective {
                    if self.objectives.len() >= 16 || self.objectives.contains(&name) {
                        return Err(self.err("duplicate objective or objective limit exceeded"));
                    }
                    self.objectives.push(name.clone());
                }
                self.type_parameters(&name)?;
                let params = self.params()?;
                self.expect("->")?;
                let result = self.ty()?;
                self.mutables.clear();
                self.pure = true;
                self.generic_scope = self.parameters.get(&name).cloned().unwrap_or_default();
                self.constant_scope = self
                    .constant_parameters
                    .get(&name)
                    .cloned()
                    .unwrap_or_default();
                // `ensures PREDICATE` without parentheses guards `learn` holes.
                if self.peek() == "ensures" && self.ts.get(self.at + 1).is_some_and(|t| t.text != "(") {
                    self.take();
                    let guard = self.expr(0)?;
                    self.eat(";");
                    self.hole_guards.insert(name.clone(), guard);
                }
                let (requires, ensures) = self.contracts()?;
                if self.eat("decreases") {
                    let measure = self.expr(0)?;
                    self.expect(";")?;
                    if p.termination.measures.insert(name.clone(), measure).is_some() {
                        return Err(self.err("duplicate termination measure"));
                    }
                }
                self.function_result = Some(result.clone());
                let statements = self.function_block(&p, &params)?;
                self.function_result = None;
                let body = self.pure_body(&statements, None, None)?;
                let body = self.contract_expression(body, &result, &requires, &ensures);
                p.functions.push(Function {
                    name,
                    params,
                    result,
                    body,
                });
            } else if self.eat("id") {
                let n = self.name()?;
                self.expect(";")?;
                p.ids.push(n);
            } else if self.eat("type") {
                let name = self.name()?;
                self.type_parameters(&name)?;
                self.expect("=")?;
                let ty = self.ty()?;
                self.expect(";")?;
                if self.aliases.insert(name.clone(), ty).is_some() {
                    return Err(format!("duplicate alias {name}"));
                }
            } else if self.eat("record") {
                let n = self.name()?;
                self.type_parameters(&n)?;
                self.expect("{")?;
                let mut fields = Vec::new();
                while !self.eat("}") {
                    let name = self.name()?;
                    self.expect(":")?;
                    let t = self.ty()?;
                    fields.push((name, t));
                    self.expect(",")?;
                }
                if p.records.insert(n.clone(), fields).is_some() {
                    return Err(format!("duplicate record {n}"));
                }
                if abstract_record {abstract_records.insert(n.clone(),p.module.clone());}
                if refined {
                    self.expect("invariant")?;
                    self.pure = true;
                    p.contracts.value_invariants.insert(n, self.expr(0)?);
                    self.expect(";")?;
                }
            } else if self.eat("enum") {
                let n = self.name()?;
                self.type_parameters(&n)?;
                self.expect("{")?;
                let mut vars = Vec::new();
                let mut payloads = Vec::new();
                let mut payload = false;
                while !self.eat("}") {
                    vars.push(self.name()?);
                    let mut fields = vec![];
                    if self.eat("(") {
                        payload = true;
                        if !self.eat(")") {
                            loop {
                                fields.push(self.ty()?);
                                if self.eat(")") {
                                    break;
                                }
                                self.expect(",")?;
                            }
                        }
                    }
                    payloads.push(fields);
                    self.expect(",")?;
                }
                if vars.is_empty()
                    || vars.len() > 64
                    || vars.iter().collect::<std::collections::BTreeSet<_>>().len() != vars.len()
                {
                    return Err(self.err("enum needs 1..64 distinct variants"));
                }
                if payload || self.parameters.contains_key(&n) {
                    let parameters = self.parameters.get(&n).cloned().unwrap_or_default();
                    let mut types = vec![];
                    for (i, fields) in payloads.into_iter().enumerate() {
                        // A nominal payload's identity depends on its declaring
                        // module/type/variant, not unrelated executable text.
                        // Its fields still bind the complete checked schema.
                        let stamp=serde_json::to_vec(&(&p.module,&n,&vars[i])).map_err(|e|e.to_string())?;
                        let record=format!("__ink_payload_{:x}",Sha256::digest(stamp));
                        if p.records.contains_key(&record) {return Err(self.err("generated payload name collision"));}
                        p.records.insert(
                            record.clone(),
                            fields
                                .into_iter()
                                .enumerate()
                                .map(|(i, t)| (format!("item{i}"), t))
                                .collect(),
                        );
                        let t = if parameters.is_empty() {
                            Type::Named(record)
                        } else {
                            self.parameters.insert(record.clone(), parameters.clone());
                            Type::Named(self.application(
                                record,
                                parameters.iter().cloned().map(Type::Named).collect(),
                            )?)
                        };
                        let _ = i;
                        types.push(t);
                    }
                    let mut sum = types.pop().unwrap();
                    for t in types.into_iter().rev() {
                        sum = Type::Result(Box::new(t), Box::new(sum));
                    }
                    if p.records
                        .insert(n.clone(), vec![("payload".into(), sum)])
                        .is_some()
                    {
                        return Err(format!("duplicate enum {n}"));
                    }
                    if self.payload_enums.insert(n, vars).is_some() {
                        return Err(self.err("duplicate payload enum"));
                    }
                } else if p.enums.insert(n.clone(), vars).is_some() {
                    return Err(format!("duplicate enum {n}"));
                }
            } else if self.peek() == "state" || self.peek() == "keep" {
                let kind = self.take();
                let name = self.name()?;
                self.expect(":")?;
                let ty = self.ty()?;
                self.expect("=")?;
                let value = self.expr(0)?;
                self.expect(";")?;
                let d = BindingDecl { name, ty, value };
                if kind == "state" {
                    p.states.push(d);
                } else {
                    p.keeps.push(d);
                }
            } else if self.eat("event") {
                let n = self.name()?;
                self.expect(":")?;
                let t = self.ty()?;
                self.expect(";")?;
                if p.events.insert(n.clone(), t).is_some() {
                    return Err(format!("duplicate event {n}"));
                }
            } else if self.peek() == "change" || self.peek() == "query" {
                let kind = if self.take() == "change" {
                    ActionKind::Change
                } else {
                    ActionKind::Query
                };
                let name = self.name()?;
                let params = self.params()?;
                self.expect("->")?;
                let result = self.ty()?;
                let mut reads = Vec::new();
                let mut writes = Vec::new();
                let mut emits = Vec::new();
                while ["reads", "writes", "emits"].contains(&self.peek()) {
                    let cap = self.take();
                    self.expect("(")?;
                    let mut ns = Vec::new();
                    if !self.eat(")") {
                        loop {
                            ns.push(self.name()?);
                            if self.eat(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    match cap.as_str() {
                        "reads" => reads.extend(ns),
                        "writes" => writes.extend(ns),
                        _ => emits.extend(ns),
                    }
                }
                if self.eat("protocol") {
                    self.expect("(")?;
                    let execution = match self.take().as_str() {
                        "preflight" => crate::protocol::Execution::Preflight,
                        "transactional" => crate::protocol::Execution::Transactional,
                        _ => return Err(self.err("protocol requires preflight or transactional")),
                    };
                    self.expect(")")?;
                    p.contracts.action_protocols.insert(name.clone(), execution);
                }
                self.mutables.clear();
                self.pure = false;
                self.generic_scope.clear();
                let (requires, mut ensures) = self.contracts()?;
                let mut captured = Vec::new();
                let mut capture_names = std::collections::BTreeMap::new();
                for (name, ty) in &params {
                    if ensures.iter().any(|(result, c, e)| {
                        result != name
                            && (crate::analysis::references_free(c, name)
                                || crate::analysis::references_free(e, name))
                    }) {
                        let fresh = self.fresh_name();
                        capture_names.insert(name.clone(), fresh.clone());
                        captured.push(Statement::Let(
                            fresh,
                            Some(ty.clone()),
                            Expr::Var(name.clone()),
                        ));
                    }
                }
                for (name, c, e) in &mut ensures {
                    let mut names = capture_names.clone();
                    names.remove(name);
                    *c = rename_expression(c, &names);
                    *e = rename_expression(e, &names);
                }
                // A linked module's state declarations need not be in this
                // source file. Explicit write roots identify assignment syntax;
                // the assembled program still checks their existence, types
                // and effects. Keep this recognition local to the action.
                let outer_state_names = self.state_names.clone();
                self.state_names.extend(writes.iter().cloned());
                let statements = self.function_block(&p, &params);
                self.state_names = outer_state_names;
                let statements = statements?;
                // Ordinary action blocks already have executable scope/return
                // semantics. Rewriting their branches changes authenticated IR.
                // Only mutable assignments need the surface continuation pass.
                let body = if self.action_assignments(&statements) {
                    self.action_body(&statements, vec![])?
                } else {
                    statements
                };
                let mut body = self.contract_returns(body, &result, &ensures);
                for (condition, error) in requires.into_iter().rev() {
                    let condition = self.readonly_contract(condition);
                    let error = self.readonly_contract(error);
                    body = vec![Statement::If(
                        condition,
                        body,
                        vec![Statement::Return(Expr::Call("Err".into(), vec![error]))],
                    )];
                }
                captured.extend(body);
                let body = captured;
                p.actions.push(Action {
                    name,
                    kind,
                    params,
                    result,
                    reads,
                    writes,
                    emits,
                    body,
                });
            } else if self.peek() == "law" {
                if !self.law_mode {
                    return Err(self.err(
                        "law declarations are external authoring source; check them with ink emit-laws",
                    ));
                }
                self.take();
                let law = self.law_declaration()?;
                if self.laws.len() >= 64 {
                    return Err(self.err("law declaration limit exceeded"));
                }
                self.laws.push(law);
            } else if self.eat("rewrite") {
                let name = self.name()?;
                let params = self.params()?;
                self.expect("{")?;
                self.expect("from")?;
                let from = self.expr(0)?;
                self.expect(";")?;
                self.expect("to")?;
                let to = self.expr(0)?;
                self.expect(";")?;
                self.expect("proof")?;
                self.expect("by")?;
                let tactic = self.name()?;
                self.expect(";")?;
                self.expect("}")?;
                p.rules.push(Rewrite {
                    name,
                    params,
                    from,
                    to,
                    tactic,
                });
            } else {
                return Err(self.err("unsupported declaration"));
            }
        }
        // A default implementation is a deterministic source-order choice.
        // Every declared implementation is checked, including unselected ones.
        let mut defaults = std::collections::BTreeSet::new();
        for implementation in &p.contracts.implementations {
            if let Some(parameters)=self.parameters.get(&implementation.specification).cloned(){
                self.parameters.insert(implementation.name.clone(),parameters);
                if let Some(constants)=self.constant_parameters.get(&implementation.specification).cloned(){self.constant_parameters.insert(implementation.name.clone(),constants);}
            }
            let spec = p.contracts.specifications.iter().find(|s|s.name==implementation.specification)
                .ok_or_else(||format!("unknown specification {}",implementation.specification))?;
            if let Some(kind) = &spec.kind {
                let action = Action { name: implementation.name.clone(), kind:kind.clone(), params:spec.params.clone(), result:spec.result.clone(), reads:spec.reads.clone(), writes:spec.writes.clone(), emits:spec.emits.clone(), body:implementation.body.clone() };
                if defaults.insert(spec.name.clone()) { let mut default=action.clone(); default.name=spec.name.clone(); p.actions.push(default); }
                p.actions.push(action);
            } else {
                let body = self.pure_body(&implementation.body,None,None)?;
                let function = Function { name:implementation.name.clone(), params:spec.params.clone(), result:spec.result.clone(), body };
                if defaults.insert(spec.name.clone()) { let mut default=function.clone(); default.name=spec.name.clone(); p.functions.push(default); }
                p.functions.push(function);
            }
        }
        p.records
            .extend(std::mem::take(&mut self.generated_records));
        crate::contracts::collections::resolve(&mut p)?;
        let mut surface=SurfaceProgram {
            program: p,
            aliases: std::mem::take(&mut self.aliases),
            parameters: std::mem::take(&mut self.parameters),
            applications: std::mem::take(&mut self.applications),
            callback_types: std::mem::take(&mut self.callback_types),
            payload_enums: std::mem::take(&mut self.payload_enums),
            matches: std::mem::take(&mut self.matches),
            constant_parameters: std::mem::take(&mut self.constant_parameters),
            abstract_records,
            access_origins: Default::default(),
            holes: std::mem::take(&mut self.holes),
            hole_guards: std::mem::take(&mut self.hole_guards),
            objectives: std::mem::take(&mut self.objectives),
            effects: std::mem::take(&mut self.effects),
            tasks: std::mem::take(&mut self.tasks),
        };
        if !surface.abstract_records.is_empty() {surface.mark_accesses()?;}
        Ok(surface)
    }
    // Contracts validate, never assume. Failure is the declared Result error.
    // They erase into normal lazy branches and lexical result bindings.
    /// `objective NAME(..)` at declaration start; consumes the keyword.
    fn objective_declaration(&mut self) -> bool {
        let starts = self.peek() == "objective"
            && self.ts.get(self.at + 1).is_some_and(|t| t.text.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_'))
            && self.ts.get(self.at + 2).is_some_and(|t| t.text == "(");
        if starts {
            self.take();
        }
        starts
    }
    /// `[ordered] effect NAME(params) -> T;` or `task NAME(params) -> T { .. }`
    /// at declaration start. Returns false, consuming nothing, otherwise.
    fn task_declaration(&mut self) -> LangResult<bool> {
        let word = |k: usize| self.ts.get(self.at + k).map(|t| t.text.clone()).unwrap_or_default();
        let ordered = word(0) == "ordered" && word(1) == "effect";
        let keyword = word(ordered as usize);
        if !["effect", "task"].contains(&keyword.as_str()) || word(ordered as usize + 2) != "(" {
            return Ok(false);
        }
        if self.law_mode {
            return Err(self.err("effects and tasks are executable source, not laws"));
        }
        if ordered {
            self.take();
        }
        self.take();
        let name = self.name()?;
        let params = self.params()?;
        self.expect("->")?;
        let result = self.ty()?;
        if keyword == "effect" {
            self.expect(";")?;
            self.effects.push(crate::tasks::EffectSpec { name, params, result, ordered });
            return Ok(true);
        }
        self.mutables.clear();
        self.pure = false;
        self.generic_scope.clear();
        self.expect("{")?;
        let mut steps = vec![];
        let ret = loop {
            if self.eat("return") {
                let e = self.expr(0)?;
                self.expect(";")?;
                self.expect("}")?;
                break e;
            }
            if self.peek() == "}" || self.peek() == "<eof>" {
                return Err(self.err("a task ends with `return EXPR;`"));
            }
            let (bind, ty) = if self.eat("let") {
                let n = self.name()?;
                let t = if self.eat(":") { Some(self.ty()?) } else { None };
                self.expect("=")?;
                (Some(n), t)
            } else {
                (None, None)
            };
            let expr = self.expr(0)?;
            let guard = if self.eat("ensures") {
                let predicate = self.expr(0)?;
                self.expect("else")?;
                Some((predicate, self.expr(0)?))
            } else {
                None
            };
            self.expect(";")?;
            steps.push(crate::tasks::StepSpec { bind, ty, expr, guard });
        };
        self.tasks.push(crate::tasks::TaskSpec { name, params, result, steps, ret });
        Ok(true)
    }
    /// `learn NAME(arg[: Type], ..): choice<T> | Mlp<I, H.., O> [else FALLBACK]`
    fn learn_hole(&mut self) -> LangResult<Expr> {
        self.expect("learn")?;
        let name = self.name()?;
        if self.law_mode {
            return Err(self.err("learn holes are executable source, not laws"));
        }
        self.expect("(")?;
        let mut args = vec![];
        if !self.eat(")") {
            loop {
                let e = self.expr(0)?;
                let t = if self.eat(":") { Some(self.ty()?) } else { None };
                args.push((e, t));
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        self.expect(":")?;
        let family = match self.take().as_str() {
            "choice" => {
                self.expect("<")?;
                let t = self.ty()?;
                self.expect(">")?;
                crate::holes::Family::Choice(t)
            }
            "Mlp" => {
                self.expect("<")?;
                let mut widths = vec![];
                loop {
                    let w = self.take();
                    widths.push(w.replace('_', "").parse::<u32>().map_err(|_| self.err("Mlp widths are integer literals"))?);
                    if self.eat(">") {
                        break;
                    }
                    self.expect(",")?;
                }
                crate::holes::Family::Mlp(widths)
            }
            other => return Err(self.err(&format!("unknown learn hole family {other}; use choice<T> or Mlp<..>"))),
        };
        let fallback = if self.eat("else") { Some(self.expr(11)?) } else { None };
        let call = Expr::Call(
            crate::holes::hole_function(&name),
            args.iter().map(|(e, _)| e.clone()).collect(),
        );
        self.holes.push(crate::holes::HoleSpec { name, args, family, fallback });
        Ok(call)
    }
    fn contracts(&mut self) -> LangResult<(Vec<(Expr, Expr)>, Vec<(String, Expr, Expr)>)> {
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        while matches!(self.peek(), "requires" | "ensures") {
            if requires.len() + ensures.len() >= 16 {
                return Err(self.err("contract clause limit exceeded"));
            }
            let pre = self.take() == "requires";
            self.expect("(")?;
            if pre {
                if !ensures.is_empty() {
                    return Err(self.err("requires must precede ensures"));
                }
                let condition = self.expr(0)?;
                self.expect(",")?;
                let error = self.expr(0)?;
                requires.push((condition, error));
            } else {
                let name = self.name()?;
                self.expect("=>")?;
                let condition = self.expr(0)?;
                self.expect(",")?;
                let error = self.expr(0)?;
                ensures.push((name, condition, error));
            }
            self.expect(")")?;
        }
        Ok((requires, ensures))
    }
    fn readonly_contract(&mut self, e: Expr) -> Expr {
        let a = self.fresh_name();
        let b = self.fresh_name();
        let receiver = self.fresh_name();
        Expr::Let(
            receiver.clone(),
            Some(Box::new(Type::Option(Box::new(Type::Unit)))),
            Box::new(Expr::Call("Some".into(), vec![Expr::Unit])),
            Box::new(Expr::Method(
                Box::new(Expr::Var(receiver)),
                "fold".into(),
                vec![
                    Expr::Lambda(a, Box::new(e.clone())),
                    Expr::Lambda(b, Box::new(e)),
                ],
            )),
        )
    }
    fn contract_expression(
        &mut self,
        body: Expr,
        result: &Type,
        requires: &[(Expr, Expr)],
        ensures: &[(String, Expr, Expr)],
    ) -> Expr {
        let mut body = if ensures.is_empty() {
            body
        } else {
            let fresh = self.fresh_name();
            let mut continuation = Expr::Var(fresh.clone());
            for (name, condition, error) in ensures.iter().rev() {
                let names = std::collections::BTreeMap::from([(name.clone(), fresh.clone())]);
                let condition = self.readonly_contract(rename_expression(condition, &names));
                let error = self.readonly_contract(rename_expression(error, &names));
                continuation = Expr::Call(
                    "choose".into(),
                    vec![
                        condition,
                        continuation,
                        Expr::Call("Err".into(), vec![error]),
                    ],
                );
            }
            Expr::Let(
                fresh,
                Some(Box::new(result.clone())),
                Box::new(body),
                Box::new(continuation),
            )
        };
        for (condition, error) in requires.iter().rev() {
            let condition = self.readonly_contract(condition.clone());
            let error = self.readonly_contract(error.clone());
            body = Expr::Call(
                "choose".into(),
                vec![condition, body, Expr::Call("Err".into(), vec![error])],
            );
        }
        body
    }
    fn contract_returns(
        &mut self,
        body: Vec<Statement>,
        result: &Type,
        ensures: &[(String, Expr, Expr)],
    ) -> Vec<Statement> {
        body.into_iter()
            .map(|statement| match statement {
                Statement::Return(e) => {
                    Statement::Return(self.contract_expression(e, result, &[], ensures))
                }
                Statement::If(c, a, b) => Statement::If(
                    c,
                    self.contract_returns(a, result, ensures),
                    self.contract_returns(b, result, ensures),
                ),
                s => s,
            })
            .collect()
    }
    fn function_block(
        &mut self,
        program: &Program,
        params: &[(String, Type)],
    ) -> LangResult<Vec<Statement>> {
        // Do not type ordinary immutable code twice. Only an unannotated
        // mutable needs its initializer's type before loop construction.
        let mut level = 0usize;
        let mut inferred = false;
        for tokens in self.ts[self.at..].windows(3) {
            match tokens[0].text.as_str() {
                "{" => level += 1,
                "}" if level <= 1 => break,
                "}" => level -= 1,
                "var" if level != 0 && tokens[2].text == "=" => {
                    inferred = true;
                    break;
                }
                _ => {}
            }
        }
        let locals = inferred.then(|| params.iter().cloned().collect());
        self.block(program, locals)
    }

    // Resolve only a type, never the value of a call. An imported receiver
    // may not yet be linked, but a comparison always has Boolean result.
    // The assembled program still checks both operands, every assignment,
    // ownership, and effects with the usual checker.
    fn initializer_type(&self, value: &Expr, env: &crate::check::Env, program: &Program) -> Option<Type> {
        // Follow a field chain once. The receiver can be a local, a call,
        // or a value from a module imported by another module.
        let mut receiver = value;
        let mut path = Vec::new();
        while let Expr::Field(base, field) = receiver {
            if path.len() >= crate::nesting::limit(128) {
                return None;
            }
            path.push(field);
            receiver = base;
        }
        let mut ty = match receiver {
            Expr::Binary(op, ..) if matches!(op.as_str(),
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||") => Some(Type::Bool),
            Expr::Record(name, _) => Some(Type::Named(name.clone())),
            Expr::Var(name) if env.contains_key(name) => env.get(name).cloned(),
            Expr::Call(name, _) => program.actions.iter()
                .find(|a| a.name == *name)
                .map(|a| a.result.clone())
                .or_else(|| crate::check::infer(receiver, env, program).ok())
                .filter(|t| *t != Type::Unknown)
                .or_else(|| {
                    if self.parameters.contains_key(name) {
                        return None;
                    }
                    program.functions.iter().find(|f| f.name == *name)
                        .map(|f| f.result.clone())
                        .or_else(|| self.imports?.results.get(name).cloned())
                }),
            _ => crate::check::infer(receiver, env, program).ok(),
        }?;
        for field in path.into_iter().rev() {
            let Type::Named(record) = &ty else {
                // Preserve built-in projection rules, including vectors.
                return crate::check::infer(value, env, program).ok().filter(|t| *t != Type::Unknown);
            };
            let fields = program.records.get(record)
                .or_else(|| self.imports?.records.get(record))?;
            ty = fields.iter().find(|(name, _)| name == field)?.1.clone();
        }
        (ty != Type::Unknown).then_some(ty)
    }

    fn block(&mut self, program: &Program, mut locals: Option<crate::check::Env>) -> LangResult<Vec<Statement>> {
        self.depth += 1;
        if self.depth > crate::nesting::limit(128) {
            return Err(self.err("block nesting limit exceeded"));
        }
        self.expect("{")?;
        let outer = self.mutables.clone();
        let mut body = Vec::new();
        while !self.eat("}") {
            if self.peek() == "var" || self.peek() == "let" {
                let mutable = self.take() == "var";
                let n = self.name()?;
                let ty = if self.eat(":") {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.expect("=")?;
                let e = self.expr(0)?;
                self.expect(";")?;
                let known = ty.clone().or_else(|| {
                    locals.as_ref().and_then(|env| self.initializer_type(&e, env, program))
                });
                if let Some(env) = &mut locals {
                    env.remove(&n);
                    if let Some(t) = &known {
                        env.insert(n.clone(), t.clone());
                    }
                }
                let annotation = if mutable {
                    let t = known.ok_or_else(|| self.err(
                        &format!("cannot infer type of mutable local {n}; supply a type annotation")
                    ))?;
                    self.mutables.insert(n.clone(), t.clone());
                    Some(t)
                } else {
                    self.mutables.remove(&n);
                    ty
                };
                body.push(Statement::Let(n, annotation, e));
            } else if self.eat("for") {
                if !self.pure {
                    return Err(
                        self.err("effectful iteration requires an explicit checked action helper")
                    );
                }
                body.extend(self.for_loop(program, locals.clone())?);
            } else if self.eat("while") {
                if !self.pure {
                    return Err(
                        self.err("effectful iteration requires an explicit checked action helper")
                    );
                }
                body.extend(self.while_loop(program, locals.clone())?);
            } else if self.ts.get(self.at + 1).is_some_and(|t| t.text == "=") {
                let begin = self.at;
                let n = self.name()?;
                if self.state_names.contains(&n) && !self.mutables.contains_key(&n) {
                    if self.pure { return Err(self.err("pure functions cannot assign state")); }
                    self.expect("=")?; let value=self.expr(0)?; self.expect(";")?;
                    let assignment=Expr::Call("__ink_state_assign".into(),vec![Expr::Var(n),value]);
                    if let Some(written) = self.written.as_mut() {
                        written.record(&assignment,self.ts[begin].offset..self.ts[self.at-1].offset,false);
                    }
                    body.push(Statement::Expr(assignment));
                    continue;
                }
                let t = self
                    .mutables
                    .get(&n)
                    .cloned()
                    .ok_or_else(|| self.err("assignment requires a mutable local"))?;
                self.expect("=")?;
                let e = self.expr(0)?;
                self.expect(";")?;
                let marker = self.assignment(n);
                body.push(Statement::Let(marker, Some(t), e));
            } else if self.eat("return") {
                let e = self.expr(0)?;
                self.expect(";")?;
                body.push(Statement::Return(e));
            } else if self.eat("if") {
                body.extend(self.conditional(
                    |p| p.block(program, locals.clone()),
                    Some(vec![]),
                    |condition, yes, no| vec![Statement::If(condition, yes, no)],
                )?);
            } else if self.eat("emit") {
                let n = self.name()?;
                self.expect("(")?;
                let e = self.expr(0)?;
                self.expect(")")?;
                self.expect(";")?;
                body.push(Statement::Emit(n, e));
            } else {
                let e = self.expr(0)?;
                self.expect(";")?;
                body.push(Statement::Expr(e));
            }
        }
        self.mutables = outer;
        self.depth -= 1;
        Ok(body)
    }

    // Surface control flow has no independent executable meaning. Elaborate
    // lexical blocks and early returns into existing Let/lazy choose nodes.
    fn pure_body(
        &mut self,
        statements: &[Statement],
        continuation: Option<Expr>,
        exit: Option<&LoopExit>,
    ) -> LangResult<Expr> {
        if statements.len() > crate::nesting::limit(crate::surface::MAX_ELABORATION_DEPTH) {
            return Err(self.err("pure block elaboration limit exceeded"));
        }
        let Some((first, rest)) = statements.split_first() else {
            return continuation
                .ok_or_else(|| self.err("pure function can fall through without returning"));
        };
        let result = match first {
            Statement::Return(e) => {
                if !rest.is_empty() {
                    return Err(self.err("unreachable statements after return"));
                }
                Self::return_value(exit, e.clone())
            }
            Statement::Let(n, _, flow) if self.loop_exits.contains(n) => {
                let next = self.pure_body(rest, continuation, exit)?;
                let value = self.fresh_name();
                Expr::Method(
                    Box::new(flow.clone()),
                    "fold".into(),
                    vec![
                        Expr::Lambda(
                            value.clone(),
                            Box::new(Self::return_value(exit, Expr::Var(value))),
                        ),
                        Expr::Lambda(n.clone(), Box::new(next)),
                    ],
                )
            }
            Statement::Let(n, t, Expr::Try(value)) => {
                let next = self.pure_body(rest, continuation, exit)?;
                let input = self.fresh_name();
                let error = self.fresh_name();
                let body = Expr::Let(
                    self.assignments.get(n).unwrap_or(n).clone(),
                    t.clone().map(Box::new),
                    Box::new(Expr::Var(input.clone())),
                    Box::new(next),
                );
                Expr::Method(
                    value.clone(),
                    "fold".into(),
                    vec![
                        Expr::Lambda(input, Box::new(body)),
                        Expr::Lambda(
                            error.clone(),
                            Box::new(Self::return_value(
                                exit,
                                Expr::Call("Err".into(), vec![Expr::Var(error)]),
                            )),
                        ),
                    ],
                )
            }
            Statement::Let(n, t, e) => Expr::Let(
                self.assignments.get(n).unwrap_or(n).clone(),
                t.clone().map(Box::new),
                Box::new(e.clone()),
                Box::new(self.pure_body(rest, continuation, exit)?),
            ),
            Statement::If(c, yes, no) => {
                // A fully returning conditional needs no continuation. Otherwise
                // both branches inherit the remaining lexical block.
                let next = if Self::returns(yes) && Self::returns(no) {
                    None
                } else {
                    Some(self.pure_body(rest, continuation, exit)?)
                };
                if next.is_none() && !rest.is_empty() {
                    return Err(self.err("unreachable statements after returning conditional"));
                }
                let yes = self.scoped_branch(yes, &std::collections::BTreeMap::new());
                let no = self.scoped_branch(no, &std::collections::BTreeMap::new());
                let a = self.pure_body(&yes, next.clone(), exit)?;
                let b = self.pure_body(&no, next, exit)?;
                Expr::Call("choose".into(), vec![c.clone(), a, b])
            }
            Statement::Expr(e) => {
                // Generated binders cannot collide with any source identifier.
                let n = self.fresh_name();
                Expr::Let(
                    n,
                    None,
                    Box::new(e.clone()),
                    Box::new(self.pure_body(rest, continuation, exit)?),
                )
            }
            Statement::Emit(..) => return Err(self.err("pure functions cannot emit events")),
        };
        self.bounded_expression(&result)?;
        Ok(result)
    }
    fn returns(statements: &[Statement]) -> bool {
        statements.iter().any(|s| match s {
            Statement::Return(_) => true,
            Statement::If(_, yes, no) => Self::returns(yes) && Self::returns(no),
            _ => false,
        })
    }
    // The first 'if' has been consumed. Parse a chain without recursive
    // calls, charging the same depth as `else { if ... }`. Read only the
    // last block here so any following operator applies to the whole chain.
    fn conditional<T>(
        &mut self,
        mut branch: impl FnMut(&mut Self) -> LangResult<T>,
        fallback: Option<T>,
        join: impl Fn(Expr, T, T) -> T,
    ) -> LangResult<T> {
        let outer = self.depth;
        let mut arms = Vec::new();
        let mut value = loop {
            let condition = self.expr(0)?;
            arms.push((condition, branch(self)?));
            if !self.eat("else") {
                break fallback.ok_or_else(|| self.err("expected 'else'"))?;
            }
            if !self.eat("if") {
                break branch(self)?;
            }
            self.depth += 1;
            if self.depth > crate::nesting::limit(128) {
                return Err(self.err("conditional nesting limit exceeded"));
            }
        };
        self.depth = outer;
        for (condition, yes) in arms.into_iter().rev() {
            value = join(condition, yes, value);
        }
        Ok(value)
    }
    fn branch_expression(&mut self) -> LangResult<Expr> {
        self.expect("{")?;
        // Keep each initializer inside the selected arm. The same lexical
        // Let nodes as a function body preserve shadowing, even in lambdas.
        let mut bindings = Vec::new();
        while self.eat("let") {
            if bindings.len() >= 128 {
                return Err(self.err("expression block binding limit exceeded"));
            }
            let name = self.name()?;
            let annotation = if self.eat(":") { Some(self.ty()?) } else { None };
            self.expect("=")?;
            let init = self.expr(0)?;
            self.expect(";")?;
            bindings.push((name, annotation, init));
        }
        let mut value = self.expr(0)?;
        self.expect("}")?;
        for (name, ty, init) in bindings.into_iter().rev() {
            value = Expr::Let(name, ty.map(Box::new), Box::new(init), Box::new(value));
        }
        self.bounded_expression(&value)?;
        Ok(value)
    }
    fn match_expression(&mut self) -> LangResult<Expr> {
        let value = self.expr(0)?;
        self.expect("{")?;
        let mut arms = vec![];
        let mut expressions = vec![value];
        while !self.eat("}") {
            let first = self.name()?;
            let (root, variant) = if self.eat(".") {
                (first, self.name()?)
            } else {
                (String::new(), first)
            };
            let mut names = vec![];
            if self.eat("(") && !self.eat(")") {
                loop {
                    names.push(self.name()?);
                    if self.eat(")") {
                        break;
                    }
                    self.expect(",")?;
                }
            }
            if names.len() > 16
                || names
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    != names.len()
            {
                return Err(self.err("invalid pattern binders"));
            }
            self.expect("=>")?;
            let mut body = self.expr(0)?;
            // Keep pattern binders lexical while the linker and hygienic
            // elaboration walk ordinary expression nodes.
            for n in names.iter().rev() {
                body = Expr::Lambda(n.clone(), Box::new(body));
            }
            expressions.push(body);
            arms.push((root, variant, names));
            if self.eat("}") {
                break;
            }
            self.expect(",")?;
        }
        if arms.is_empty() || arms.len() > 64 {
            return Err(self.err("match requires 1..64 arms"));
        }
        let marker = format!("__ink_match_{}_{}", self.application_prefix, self.fresh);
        self.fresh += 1;
        self.matches.insert(marker.clone(), arms);
        Ok(Expr::Call(marker, expressions))
    }
    fn fresh_name(&mut self) -> String {
        loop {
            let name = format!("__ink_local_{}", self.fresh);
            self.fresh += 1;
            if !self.generated_name_in_source(&name) {
                return name;
            }
        }
    }
    fn scoped_branch(
        &mut self,
        body: &[Statement],
        outer: &std::collections::BTreeMap<String, String>,
    ) -> Vec<Statement> {
        let mut names = outer.clone();
        body.iter()
            .map(|s| match s {
                Statement::Let(n, t, e) => {
                    let value = rename_expression(e, &names);
                    if let Some(target) = self.assignments.get(n).cloned() {
                        let marker = self.assignment(names.get(&target).unwrap_or(&target).clone());
                        return Statement::Let(marker, t.clone(), value);
                    }
                    let fresh = self.fresh_name();
                    if self.loop_exits.contains(n) {
                        self.loop_exits.insert(fresh.clone());
                    }
                    names.insert(n.clone(), fresh.clone());
                    Statement::Let(fresh, t.clone(), value)
                }
                Statement::Return(e) => Statement::Return(rename_expression(e, &names)),
                Statement::Expr(e) => Statement::Expr(rename_expression(e, &names)),
                Statement::If(c, a, b) => Statement::If(
                    rename_expression(c, &names),
                    self.scoped_branch(a, &names),
                    self.scoped_branch(b, &names),
                ),
                Statement::Emit(n, e) => Statement::Emit(n.clone(), rename_expression(e, &names)),
            })
            .collect()
    }
    fn assignment(&mut self, target: String) -> String {
        let marker = self.fresh_name();
        self.assignments.insert(marker.clone(), target);
        marker
    }
    fn action_assignments(&self, body: &[Statement]) -> bool {
        let mut pending: Vec<_> = body.iter().collect();
        while let Some(statement) = pending.pop() {
            match statement {
                Statement::Let(name, ..) if self.assignments.contains_key(name) => return true,
                Statement::If(_, a, b) => {
                    pending.extend(a);
                    pending.extend(b);
                }
                _ => {}
            }
        }
        false
    }
    fn action_body(
        &mut self,
        body: &[Statement],
        continuation: Vec<Statement>,
    ) -> LangResult<Vec<Statement>> {
        // Split at guaranteed returns. Later source statements remain bound and
        // checked, but a returning segment must not inherit its caller's
        // continuation. Iteration avoids recursion through long dead tails.
        let mut result = Vec::new();
        let mut start = 0;
        for (i, statement) in body.iter().enumerate() {
            let returning = match statement {
                Statement::Return(_) => true,
                Statement::If(_, a, b) => Self::returns(a) && Self::returns(b),
                _ => false,
            };
            if returning {
                result.extend(self.action_segment(&body[start..=i], vec![])?);
                start = i + 1;
            }
        }
        let next = if start == 0 { continuation } else { vec![] };
        result.extend(self.action_segment(&body[start..], next)?);
        Ok(result)
    }
    fn action_segment(
        &mut self,
        body: &[Statement],
        continuation: Vec<Statement>,
    ) -> LangResult<Vec<Statement>> {
        // Flat blocks are iterative; only lexical branches recurse. Long legal
        // action bodies must reach the later bounded transition checker.
        let mut out: std::collections::VecDeque<Statement> = continuation.into();
        for (i, first) in body.iter().enumerate().rev() {
            match first {
                Statement::Return(e) => {
                    if i + 1 < body.len() {
                        return Err(self.err("unreachable statements after return"));
                    }
                    out = vec![Statement::Return(e.clone())].into();
                }
                // Only branches containing local reassignments can leave
                // different lexical bindings for the rest of this segment.
                // Ordinary branches already have executable block semantics,
                // including effects and early returns. Keep the suffix in the
                // parent instead of copying it into every path. This also
                // preserves the scope of names in the two arms.
                Statement::If(_, a, b)
                    if !self.action_assignments(a) && !self.action_assignments(b) =>
                {
                    out.push_front(first.clone());
                }
                Statement::If(c, a, b) => {
                    let returning = Self::returns(a) && Self::returns(b);
                    let next = if returning {
                        vec![]
                    } else {
                        std::mem::take(&mut out).into_iter().collect()
                    };
                    self.bounded_block(&next)?;
                    let a = self.scoped_branch(a, &Default::default());
                    let b = self.scoped_branch(b, &Default::default());
                    let a = self.action_body(&a, next.clone())?;
                    let b = self.action_body(&b, next)?;
                    // Legacy actions may keep a typed fallback after branches
                    // that both return. Preserve those source statements for
                    // complete-code binding; execution still stops in the branch.
                    out.push_front(Statement::If(c.clone(), a, b));
                }
                _ => {
                    let first = match first {
                        Statement::Let(n, t, e) => Statement::Let(
                            self.assignments.get(n).unwrap_or(n).clone(),
                            t.clone(),
                            e.clone(),
                        ),
                        _ => first.clone(),
                    };
                    out.push_front(first);
                }
            }
        }
        Ok(out.into_iter().collect())
    }
    fn bounded_block(&self, body: &[Statement]) -> LangResult<()> {
        let mut stack: Vec<_> = body.iter().collect();
        let mut nodes = 0usize;
        let mut bytes = 0usize;
        while let Some(s) = stack.pop() {
            nodes += 1;
            let expression = match s {
                Statement::Let(_, _, e)
                | Statement::Return(e)
                | Statement::Emit(_, e)
                | Statement::Expr(e) => e,
                Statement::If(e, a, b) => {
                    stack.extend(a);
                    stack.extend(b);
                    e
                }
            };
            let mut es = vec![expression];
            while let Some(e) = es.pop() {
                nodes += 1;
                bytes = bytes.saturating_add(expression_weight(e));
                match e {
                    Expr::Neg(x) | Expr::Field(x, _) | Expr::Lambda(_, x) | Expr::Try(x) => {
                        es.push(x)
                    }
                    Expr::Binary(_, a, b) | Expr::Let(_, _, a, b) => {
                        es.push(a);
                        es.push(b);
                    }
                    Expr::Call(_, a) => es.extend(a),
                    Expr::Method(x, _, a) => {
                        es.push(x);
                        es.extend(a);
                    }
                    Expr::Record(_, fs) => es.extend(fs.iter().map(|(_, e)| e)),
                    _ => (),
                }
                if nodes > 50_000 || bytes > 8_000_000 {
                    return Err(self.err("action elaboration size limit exceeded"));
                }
            }
        }
        Ok(())
    }
    // Bodies are hygienically renamed before this analysis: shadowed locals
    // and loop items have fresh identities, while assignments retain their
    // exact outer target. Keep readonly references as well as writes, so an
    // affine owner remains available across iterations without being captured.
    fn loop_variables(
        &self,
        mut variables: std::collections::BTreeMap<String, Type>,
        body: &[Statement],
        condition: Option<&Expr>,
    ) -> std::collections::BTreeMap<String, Type> {
        let mut used = std::collections::BTreeSet::new();
        if let Some(condition) = condition {
            used.extend(crate::analysis::free_variables(condition));
        }
        let mut pending: Vec<_> = body.iter().collect();
        while let Some(statement) = pending.pop() {
            match statement {
                Statement::Let(name, _, expression) => {
                    used.extend(crate::analysis::free_variables(expression));
                    if let Some(target) = self.assignments.get(name) {
                        used.insert(target.clone());
                    }
                }
                Statement::If(condition, yes, no) => {
                    used.extend(crate::analysis::free_variables(condition));
                    pending.extend(yes);
                    pending.extend(no);
                }
                Statement::Return(expression)
                | Statement::Expr(expression)
                | Statement::Emit(_, expression) => {
                    used.extend(crate::analysis::free_variables(expression));
                }
            }
        }
        variables.retain(|name, _| used.contains(name));
        variables
    }
    fn for_loop(&mut self, program: &Program, mut locals: Option<crate::check::Env>) -> LangResult<Vec<Statement>> {
        let item = self.name()?;
        self.expect("in")?;
        let input = self.expr(0)?;
        let range = if self.eat("..") {
            let Expr::Num(start) = input else {
                return Err(self.err("range start requires a literal"));
            };
            let Expr::Num(end) = self.expr(0)? else {
                return Err(self.err("range end requires a literal"));
            };
            if start > u32::MAX as u64 || end > u32::MAX as u64 || end.saturating_sub(start) > 65536
            {
                return Err(self.err("range exceeds iteration bound"));
            }
            Some((start, end.saturating_sub(start)))
        } else {
            None
        };
        let all_variables = self.mutables.clone();
        self.mutables.remove(&item);
        if let Some(env) = &mut locals {
            let it = if range.is_some() {
                Some(Type::U32)
            } else if let Some(Type::List(t)) = self.initializer_type(&input, env, program) {
                Some(*t)
            } else {
                None
            };
            env.remove(&item);
            if let Some(t) = it { env.insert(item.clone(), t); }
        }
        let body = self.block(program, locals)?;
        self.mutables = all_variables.clone();
        let element = self.fresh_name();
        let scoped = self.scoped_branch(&body, &[(item, element.clone())].into_iter().collect());
        let variables = self.loop_variables(all_variables, &scoped, None);
        let LoopBody {
            seed, stop, mut step, record, returning, acc: accumulator, index,
        } = self.loop_body(&scoped, &variables, None)?;
        let (source, item, ordinary, until) = if let Some((start, count)) = range {
            let value = if start == 0 {
                Expr::Var(index.clone())
            } else {
                Expr::Binary(
                    "+".into(),
                    Box::new(Expr::Var(index.clone())),
                    Box::new(Expr::Num(start)),
                )
            };
            step = Expr::Let(
                element,
                Some(Box::new(Type::U32)),
                Box::new(value),
                Box::new(step),
            );
            (Expr::Num(count), index, "repeat", "repeat_until")
        } else {
            (input, element, "foldl", "fold_until")
        };
        let mut args = vec![source, seed];
        let op = if let Some(predicate) = stop {
            // fold_until includes the item that satisfies its stop test.
            // For a source return the preceding step already produced the
            // answer, so pass it through without entering the body again.
            // repeat_until instead stops before calling its step.
            if range.is_none() {
                step = Expr::Call(
                    "choose".into(),
                    vec![predicate.clone(), Expr::Var(accumulator.clone()), step],
                );
            }
            let test = Expr::Lambda(accumulator.clone(), Box::new(predicate));
            args.push(if range.is_some() {
                test
            } else {
                Expr::Lambda(item.clone(), Box::new(test))
            });
            until
        } else {
            ordinary
        };
        args.push(Expr::Lambda(
            item,
            Box::new(Expr::Lambda(accumulator, Box::new(step))),
        ));
        Ok(self.loop_result(variables, Expr::Call(op.into(), args), record, returning))
    }
    fn while_loop(&mut self, program: &Program, locals: Option<crate::check::Env>) -> LangResult<Vec<Statement>> {
        let condition = self.expr(0)?;
        self.expect("limit")?;
        let Expr::Num(limit) = self.expr(0)? else {
            return Err(self.err("while requires a literal iteration limit"));
        };
        if limit > 65536 {
            return Err(self.err("while exceeds iteration bound"));
        }
        let all_variables = self.mutables.clone();
        let body = self.block(program, locals)?;
        let scoped = self.scoped_branch(&body, &Default::default());
        let variables = self.loop_variables(all_variables, &scoped, Some(&condition));
        let LoopBody {
            seed, stop, step, record, returning, acc, index,
        } = self.loop_body(&scoped, &variables, Some(&condition))?;
        let iteration = Expr::Call(
            "repeat_until".into(),
            vec![
                Expr::Num(limit),
                seed,
                Expr::Lambda(acc.clone(), Box::new(stop.expect("while condition"))),
                Expr::Lambda(index, Box::new(Expr::Lambda(acc, Box::new(step)))),
            ],
        );
        Ok(self.loop_result(variables, iteration, record, returning))
    }

    fn loop_record(&mut self, fields: Vec<(String, Type)>) -> LangResult<String> {
        let record = format!("__ink_loop_{}_{}", self.application_prefix, self.fresh);
        self.fresh += 1;
        if self.generated_name_in_source(&record) {
            return Err(self.err("generated loop state collision"));
        }
        self.generated_records.insert(record.clone(), fields);
        let record = if self.generic_scope.is_empty() {
            record
        } else {
            self.parameters
                .insert(record.clone(), self.generic_scope.clone());
            self.constant_parameters
                .insert(record.clone(), self.constant_scope.clone());
            self.application(
                record,
                self.generic_scope
                    .iter()
                    .cloned()
                    .map(Type::Named)
                    .collect(),
            )?
        };
        Ok(record)
    }

    // Only the function answer belongs in an immutable Option. Loop locals
    // may own temporary storage, so keep them in a sibling record. The stop
    // predicate reads only the tag and projected condition inputs on loan.
    fn loop_flow(exit: &LoopExit, state: Expr, answer: Option<Expr>) -> Expr {
        Expr::Record(
            exit.record.clone(),
            vec![
                ("stopped".into(), Expr::Bool(answer.is_some())),
                ("locals".into(), state),
                ("answer".into(), match answer {
                    Some(value) => Expr::Call("Some".into(), vec![value]),
                    None => Expr::Var("None".into()),
                }),
            ],
        )
    }
    fn return_value(exit: Option<&LoopExit>, value: Expr) -> Expr {
        match exit {
            Some(frame) => Self::loop_flow(frame, frame.retired.clone(), Some(value)),
            None => value,
        }
    }
    fn empty_owner(kind: &str) -> Expr {
        Expr::Method(Box::new(Expr::Var(kind.into())), "empty".into(), vec![])
    }
    fn loop_body(
        &mut self,
        body: &[Statement],
        variables: &std::collections::BTreeMap<String, Type>,
        condition: Option<&Expr>,
    ) -> LangResult<LoopBody> {
        if variables.len() > 16 {
            return Err(self.err("loop state exceeds 16 mutable locals"));
        }
        let mut returning = false;
        let mut pending: Vec<_> = body.iter().collect();
        while let Some(statement) = pending.pop() {
            match statement {
                Statement::Emit(..) => return Err(self.err("pure functions cannot emit events")),
                Statement::Return(_) | Statement::Let(_, _, Expr::Try(_)) => returning = true,
                Statement::Let(n, ..) if self.loop_exits.contains(n) => returning = true,
                Statement::If(_, yes, no) => {
                    pending.extend(yes);
                    pending.extend(no);
                }
                _ => {}
            }
        }
        let record = self.loop_record(
            variables.iter().map(|(n, t)| (n.clone(), t.clone())).collect(),
        )?;
        let exit = if returning {
            let result = self.function_result.clone().ok_or_else(|| {
                self.err("loop return requires an enclosing pure function")
            })?;
            // A return expression may itself consume a carried owner. Its
            // slot is dead on that path, so never move that owner again.
            let retired = Expr::Record(
                record.clone(),
                variables.iter().map(|(n, t)| {
                    let field = match t {
                        Type::Buffer(_) => Self::empty_owner("Buffer"),
                        Type::Map(..) => Self::empty_owner("Map"),
                        _ => Expr::Var(n.clone()),
                    };
                    (n.clone(), field)
                }).collect(),
            );
            let wrapper = self.loop_record(vec![
                ("stopped".into(), Type::Bool),
                ("locals".into(), Type::Named(record.clone())),
                ("answer".into(), Type::Option(Box::new(result))),
            ])?;
            Some(LoopExit { record: wrapper, retired })
        } else {
            None
        };
        let acc = self.fresh_name();
        let index = self.fresh_name();
        let state = Expr::Record(
            record.clone(),
            variables.keys().map(|n| (n.clone(), Expr::Var(n.clone()))).collect(),
        );
        let seed = match &exit {
            Some(frame) => Self::loop_flow(frame, state, None),
            None => state,
        };
        let mut step = self.pure_body(body, Some(seed.clone()), exit.as_ref())?;
        let field = |n: &str| Expr::Field(Box::new(Expr::Var(acc.clone())), n.into());
        let locals = if returning { field("locals") } else { Expr::Var(acc.clone()) };
        let read = |n: &String| Expr::Field(Box::new(locals.clone()), n.clone());
        let finished = condition.map(|test| Expr::Binary(
            "==".into(),
            Box::new(map_free(test, variables, &|n, _| read(n))),
            Box::new(Expr::Bool(false)),
        ));
        let stop = match (returning, finished) {
            (true, Some(done)) => Some(Expr::Call(
                "choose".into(),
                vec![field("stopped"), Expr::Bool(true), done],
            )),
            (true, None) => Some(field("stopped")),
            (false, done) => done,
        };
        for (n, t) in variables.iter().rev() {
            step = Expr::Let(
                n.clone(),
                Some(Box::new(t.clone())),
                Box::new(read(n)),
                Box::new(step),
            );
        }
        Ok(LoopBody {
            seed, step, stop, record: exit.map_or(record, |frame| frame.record),
            returning, acc, index,
        })
    }
    fn resume_local(&mut self, out: &mut Vec<Statement>, field: Expr, ty: &Type) -> Expr {
        let mut snapshot = |method: &str| {
            let name = self.fresh_name();
            out.push(Statement::Let(
                name.clone(),
                None,
                Expr::Method(Box::new(field.clone()), method.into(), vec![]),
            ));
            Expr::Var(name)
        };
        match ty {
            Type::Buffer(_) => Expr::Call("buffer".into(), vec![snapshot("freeze")]),
            Type::Map(key, _) => {
                // keys() and values() are aligned in map order. The size
                // before inserting each distinct key is its exact index.
                let keys = snapshot("keys");
                let values = snapshot("values");
                let item = self.fresh_name();
                let acc = self.fresh_name();
                let k = self.fresh_name();
                let index = Expr::Method(Box::new(Expr::Var(acc.clone())), "len".into(), vec![]);
                let fallback = if **key == Type::Bool { Expr::Bool(false) } else { Expr::Num(0) };
                let step = Expr::Let(
                    k.clone(),
                    Some(key.clone()),
                    Box::new(Expr::Method(Box::new(keys), "at_or".into(), vec![index, fallback])),
                    Box::new(Expr::Method(
                        Box::new(Expr::Var(acc.clone())),
                        "set".into(),
                        vec![Expr::Var(k), Expr::Var(item.clone())],
                    )),
                );
                Expr::Call("foldl".into(), vec![
                    values,
                    Self::empty_owner("Map"),
                    Expr::Lambda(item, Box::new(Expr::Lambda(acc, Box::new(step)))),
                ])
            }
            _ => field,
        }
    }
    fn loop_result(
        &mut self,
        variables: std::collections::BTreeMap<String, Type>,
        iteration: Expr,
        record: String,
        returning: bool,
    ) -> Vec<Statement> {
        let value = self.fresh_name();
        let mut out = vec![Statement::Let(
            value.clone(),
            Some(Type::Named(record)),
            iteration,
        )];
        let locals = if returning {
            Expr::Field(Box::new(Expr::Var(value.clone())), "locals".into())
        } else {
            Expr::Var(value.clone())
        };
        let mut restore = Vec::new();
        for (n, t) in variables {
            let field = Expr::Field(Box::new(locals.clone()), n.clone());
            // Option.fold's continuation is read-only over captures. Transfer
            // direct owners through immutable views once at the boundary,
            // never per step. Only the fallthrough arm recreates an owner.
            let read = if returning {
                self.resume_local(&mut out, field, &t)
            } else {
                field
            };
            restore.push(Statement::Let(self.assignment(n), Some(t), read));
        }
        if returning {
            let binding = self.fresh_name();
            self.loop_exits.insert(binding.clone());
            out.push(Statement::Let(
                binding,
                None,
                Expr::Field(Box::new(Expr::Var(value)), "answer".into()),
            ));
        }
        out.extend(restore);
        out
    }
}

// Include annotation trees in expansion bounds: surface branching duplicates
// types as well as expression nodes. The walk does not recurse on source depth.
fn expression_weight(e: &Expr) -> usize {
    let mut bytes = 256usize;
    match e {
        Expr::String(n)
        | Expr::Var(n)
        | Expr::Call(n, _)
        | Expr::Method(_, n, _)
        | Expr::Field(_, n)
        | Expr::Lambda(n, _) => bytes = bytes.saturating_add(n.len()),
        Expr::Record(n, fs) => {
            bytes = bytes.saturating_add(n.len());
            for (n, _) in fs {
                bytes = bytes.saturating_add(n.len() + 32);
            }
        }
        Expr::Let(n, t, _, _) => {
            bytes = bytes.saturating_add(n.len());
            let mut ts: Vec<&Type> = t.iter().map(|t| t.as_ref()).collect();
            while let Some(t) = ts.pop() {
                bytes = bytes.saturating_add(128);
                match t {
                    Type::Named(n) => bytes = bytes.saturating_add(n.len()),
                    Type::List(x) | Type::Buffer(x) | Type::Option(x) | Type::Vector(x, _) => {
                        ts.push(x)
                    }
                    Type::Result(a, b) | Type::Map(a, b) | Type::Table(a, b) => {
                        ts.push(a);
                        ts.push(b);
                    }
                    _ => (),
                }
            }
        }
        _ => (),
    }
    bytes
}

pub(crate) fn rename_expression(e: &Expr, names: &std::collections::BTreeMap<String, String>) -> Expr {
    map_free(e, names, &|_, n| Expr::Var(n.clone()))
}

// Replacement values must reference fresh names. Respect shadowing in both
// lambda and let bodies, but keep the outer scope in the initializer.
fn map_free<T: Clone>(
    e: &Expr,
    names: &std::collections::BTreeMap<String, T>,
    value: &impl Fn(&String, &T) -> Expr,
) -> Expr {
    let rename = |x: &Expr| Box::new(map_free(x, names, value));
    match e {
        Expr::Var(n) => names.get(n).map(|t| value(n, t)).unwrap_or_else(|| e.clone()),
        Expr::Neg(a) => Expr::Neg(rename(a)),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), rename(a), rename(b)),
        Expr::Call(n, a) => Expr::Call(
            n.clone(),
            a.iter().map(|e| map_free(e, names, value)).collect(),
        ),
        Expr::Method(x, n, a) => Expr::Method(
            rename(x),
            n.clone(),
            a.iter().map(|e| map_free(e, names, value)).collect(),
        ),
        Expr::Field(x, n) => Expr::Field(rename(x), n.clone()),
        Expr::Record(n, fs) => Expr::Record(
            n.clone(),
            fs.iter()
                .map(|(n, e)| (n.clone(), map_free(e, names, value)))
                .collect(),
        ),
        Expr::Try(x) => Expr::Try(rename(x)),
        Expr::Lambda(n, b) => {
            let mut local = names.clone();
            local.remove(n);
            Expr::Lambda(n.clone(), Box::new(map_free(b, &local, value)))
        }
        Expr::Let(n, t, a, b) => {
            let mut local = names.clone();
            local.remove(n);
            Expr::Let(
                n.clone(),
                t.clone(),
                rename(a),
                Box::new(map_free(b, &local, value)),
            )
        }
        _ => e.clone(),
    }
}

pub fn parse(s: &str) -> LangResult<Program> {
    parse_with_record_names(s, std::iter::empty())
}

/// Frontends may recognize imported record constructors while parsing. Names
/// confer no type authority: the assembled program must still pass all checks.
pub fn parse_with_record_names(
    s: &str,
    imported_records: impl IntoIterator<Item = String>,
) -> LangResult<Program> {
    parse_surface(s, imported_records)?.elaborate()
}

/// Linked frontends merge surface declarations before bounded elaboration.
/// This value confers no execution or checking authority.
pub fn parse_surface(
    s: &str,
    imported_records: impl IntoIterator<Item = String>,
) -> LangResult<SurfaceProgram> {
    parser(s, imported_records, false)?.program()
}

/// Retry a module whose mutable locals need a linked declaration. Do not cache
/// this surface by source text alone, since imported signatures can change.
pub fn parse_with_initializers(
    source: &str,
    imported_records: impl IntoIterator<Item = String>,
    imports: &InitializerTypes,
    observe: bool,
) -> LangResult<(SurfaceProgram, Option<crate::origins::Parsed>)> {
    let mut parser = parser(source, imported_records, false)?;
    parser.imports = Some(imports);
    parser.written = observe.then(Box::default);
    let surface = parser.program()?;
    Ok((surface, parser.written.take().map(|w| crate::origins::Parsed(*w))))
}

struct Probe {
    needle: Expr,
    ranges: Vec<std::ops::Range<usize>>,
}

/// Collect parser occurrences only on explicit diagnostic or debug replays.
pub fn parse_with_origins(
    source: &str,
    imported_records: impl IntoIterator<Item = String>,
) -> LangResult<(SurfaceProgram, crate::origins::Parsed)> {
    let mut parser = parser(source, imported_records, false)?;
    parser.written = Some(Box::default());
    let surface = parser.program()?;
    let written = parser.written.take().ok_or("missing parser observations")?;
    Ok((surface, crate::origins::Parsed(*written)))
}

/// Parse only for an exact structural lookup. No span is serialized in the
/// executable IR. Callers should check occurrence counts after elaboration.
pub fn expression_ranges(
    source: &str,
    imported_records: impl IntoIterator<Item = String>,
    needle: Expr,
) -> LangResult<Vec<std::ops::Range<usize>>> {
    let mut parser = parser(source, imported_records, false)?;
    parser.probe = Some(Box::new(Probe { needle, ranges: vec![] }));
    parser.program()?;
    Ok(parser.probe.take().ok_or("missing expression probe")?.ranges)
}

/// An external law source: its helper declarations and its `law` and
/// `rewrite` declarations. Laws are not executable declarations.
pub struct LawSource {
    pub program: Program,
    pub laws: Vec<crate::law_syntax::LawDecl>,
}

/// Parse an external law source. Function types of law parameters are
/// resolved here and do not reach executable elaboration.
pub fn parse_law_source(s: &str) -> LangResult<LawSource> {
    let mut p = parser(s, std::iter::empty(), true)?;
    // Law parameter function types were resolved and removed while parsing.
    let surface = p.program()?;
    let laws = std::mem::take(&mut p.laws);
    Ok(LawSource {
        program: surface.elaborate()?,
        laws,
    })
}

/// Byte ceiling after namespace expansion. Distribution loaders also bound
/// the original file, aggregate sources and the number of tokens.
pub const MAX_SOURCE_BYTES: usize = 32_000_000;
pub const MAX_SOURCE_TOKENS: usize = 2_000_000;

fn parser<'a>(
    s: &str,
    imported_records: impl IntoIterator<Item = String>,
    law_mode: bool,
) -> LangResult<Parser<'a>> {
    let maximum = if law_mode { 1_000_000 } else { MAX_SOURCE_BYTES };
    if s.len() > maximum {
        return Err(format!("source exceeds {maximum} byte parser limit"));
    }
    let imported_records: Vec<_> = imported_records.into_iter()
        .take(crate::core::MAX_DECLARATIONS + 1).collect();
    if imported_records.len() > crate::core::MAX_DECLARATIONS || imported_records.iter().any(|n| n.len() > 128) {
        return Err("imported record-name limit exceeded".into());
    }
    let ts = lex(s)?;
    let records = ts
        .windows(2)
        .filter(|w| w[0].text == "record" || w[0].text == "type")
        .map(|w| w[1].text.clone())
        .chain(imported_records)
        .collect();
    let state_names=ts.windows(2).filter(|w|w[0].text=="state").map(|w|w[1].text.clone()).collect();
    Ok(Parser {
        imports: None,
        function_result: None,
        loop_exits: Default::default(),
        probe: None,
        written: None,
        state_names,
        generated_candidates: Default::default(),
        ts,
        at: 0,
        depth: 0,
        records,
        fresh: 0,
        aliases: Default::default(),
        parameters: Default::default(),
        applications: Default::default(),
        application_prefix: format!("{:x}", Sha256::digest(s.as_bytes())),
        mutables: Default::default(),
        assignments: Default::default(),
        generated_records: Default::default(),
        generic_scope: vec![],
        pure: false,
        callback_types: Default::default(),
        payload_enums: Default::default(),
        matches: Default::default(),
        constant_parameters: Default::default(),
        constant_scope: Default::default(),
        law_mode,
        laws: vec![],
        holes: vec![],
        hole_guards: Default::default(),
        objectives: vec![],
        effects: vec![],
        tasks: vec![],
    })
}


/// Law declarations and their proof tactics (external law sources only).
impl Parser<'_> {
    fn law_declaration(&mut self) -> LangResult<crate::law_syntax::LawDecl> {
        use crate::law_syntax::{AssumeDecl, LawDecl, Tactic};
        let name = self.name()?;
        let mut types = vec![];
        if self.eat("<") {
            loop {
                if types.len() >= 16 {
                    return Err(self.err("law type parameter limit exceeded"));
                }
                types.push(self.name()?);
                if self.peek() == ">" || self.peek() == ">=" {
                    self.expect(">")?;
                    break;
                }
                self.expect(",")?;
            }
        }
        let before: std::collections::BTreeSet<String> =
            self.callback_types.keys().cloned().collect();
        let raw = self.params()?;
        let params = raw
            .into_iter()
            .map(|(n, t)| Ok((n, self.law_sort(&t, 0)?)))
            .collect::<LangResult<Vec<_>>>()?;
        self.mutables.clear();
        self.pure = true;
        self.generic_scope = types.clone();
        self.constant_scope = Default::default();
        self.expect("{")?;
        let mut requires = vec![];
        let mut assumes = vec![];
        let mut statement = None;
        let mut proof = None;
        while !self.eat("}") {
            if self.eat("requires") {
                let label = if self.ts.get(self.at + 1).is_some_and(|t| t.text == ":")
                    && self.peek().bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    let n = self.name()?;
                    self.expect(":")?;
                    Some(n)
                } else {
                    None
                };
                requires.push((label, self.expr(0)?));
                self.expect(";")?;
            } else if self.eat("assume") {
                let name = self.name()?;
                let params = self.params()?;
                let mut conditions = vec![];
                if self.eat("requires") {
                    loop {
                        conditions.push(self.expr(0)?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                self.expect(":")?;
                let (from, to) = Self::equation(self.expr(0)?);
                self.expect(";")?;
                assumes.push(AssumeDecl {
                    name,
                    params,
                    requires: conditions,
                    from,
                    to,
                });
            } else if self.eat("proof") {
                if proof.is_some() {
                    return Err(self.err("duplicate law proof"));
                }
                self.expect("by")?;
                proof = Some(self.tactic()?);
                self.expect(";")?;
            } else if self.eat("from") {
                if statement.is_some() {
                    return Err(self.err("duplicate law statement"));
                }
                let from = self.expr(0)?;
                self.expect(";")?;
                self.expect("to")?;
                let to = self.expr(0)?;
                self.expect(";")?;
                statement = Some((from, to));
            } else {
                if statement.is_some() {
                    return Err(self.err("duplicate law statement"));
                }
                let e = self.expr(0)?;
                self.expect(";")?;
                statement = Some(Self::equation(e));
            }
        }
        // Function types of law parameters never reach executable elaboration.
        let created: Vec<String> = self
            .callback_types
            .keys()
            .filter(|k| !before.contains(*k))
            .cloned()
            .collect();
        for k in created {
            self.callback_types.remove(&k);
        }
        self.generic_scope.clear();
        let (from, to) = statement.ok_or_else(|| self.err("law requires a statement"))?;
        Ok(LawDecl {
            name,
            types,
            params,
            requires,
            assumes,
            from,
            to,
            proof: proof.unwrap_or(Tactic::Normalize),
        })
    }
    /// A top-level `a == b` is the equation a = b; any other statement is a
    /// Bool fact `e = true`.
    fn equation(e: Expr) -> (Expr, Expr) {
        match e {
            Expr::Binary(op, a, b) if op == "==" => (*a, *b),
            e => (e, Expr::Bool(true)),
        }
    }
    fn law_sort(&self, t: &Type, depth: usize) -> LangResult<crate::semantic::Sort> {
        if depth > 16 {
            return Err("law function type nesting limit".into());
        }
        Ok(match t {
            Type::Named(n) if self.callback_types.contains_key(n) => {
                let (a, b) = &self.callback_types[n];
                crate::semantic::arrow(self.law_sort(a, depth + 1)?, self.law_sort(b, depth + 1)?)
            }
            t => {
                if self.contains_callback(t) {
                    return Err("function types may only be law parameters".into());
                }
                crate::semantic::value(t.clone())
            }
        })
    }
    fn contains_callback(&self, t: &Type) -> bool {
        match t {
            Type::Named(n) => self.callback_types.contains_key(n),
            Type::List(x) | Type::Buffer(x) | Type::Option(x) | Type::Vector(x, _) => {
                self.contains_callback(x)
            }
            Type::Map(a, b) | Type::Table(a, b) | Type::Result(a, b) => {
                self.contains_callback(a) || self.contains_callback(b)
            }
            _ => false,
        }
    }
    fn tactics(&mut self) -> LangResult<Vec<crate::law_syntax::Tactic>> {
        self.expect("(")?;
        let mut out = vec![];
        if !self.eat(")") {
            loop {
                if out.len() >= 64 {
                    return Err(self.err("tactic list limit exceeded"));
                }
                out.push(self.tactic()?);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(out)
    }
    fn tactic(&mut self) -> LangResult<crate::law_syntax::Tactic> {
        use crate::law_syntax::{HypothesisRef, Tactic};
        self.depth += 1;
        if self.depth > crate::nesting::limit(128) {
            return Err(self.err("proof nesting limit exceeded"));
        }
        let word = self.name()?;
        let t = match word.as_str() {
            "normalize" | "computation" => Tactic::Normalize,
            "provided" => Tactic::Provided,
            "hypothesis" => {
                let token = self.take();
                Tactic::Hypothesis(if token.bytes().all(|c| c.is_ascii_digit()) {
                    HypothesisRef::Index(token.parse().map_err(|_| "hypothesis index")?)
                } else {
                    HypothesisRef::Name(token)
                })
            }
            "ih" => {
                let mut args = vec![];
                if self.eat("(") {
                    loop {
                        let n = self.name()?;
                        self.expect("=")?;
                        args.push((n, self.expr(0)?));
                        if self.eat(")") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Tactic::Ih(args)
            }
            "symmetry" => {
                self.expect("(")?;
                let t = self.tactic()?;
                self.expect(")")?;
                Tactic::Symmetry(Box::new(t))
            }
            "congruence" => Tactic::Congruence(self.tactics()?),
            "calc" => {
                self.expect("{")?;
                self.expect("_")?;
                let mut middles = vec![];
                let mut proofs = vec![];
                loop {
                    self.expect("==")?;
                    let e = self.expr(0)?;
                    self.expect("by")?;
                    proofs.push(self.tactic()?);
                    self.expect(";")?;
                    if matches!(&e, Expr::Var(n) if n == "_") {
                        break;
                    }
                    if middles.len() >= 64 {
                        return Err(self.err("calculation step limit exceeded"));
                    }
                    middles.push(e);
                }
                self.expect("}")?;
                Tactic::Calc { middles, proofs }
            }
            "cases" => {
                let condition = self.expr(0)?;
                self.expect("{")?;
                if matches!(self.peek(), "none" | "some" | "ok" | "err") {
                    let Expr::Var(variable) = condition else {
                        return Err(self.err("variant cases take a variable"));
                    };
                    let mut slots: [Option<(Option<String>, Tactic)>; 4] = Default::default();
                    while !self.eat("}") {
                        let label = self.take();
                        let at = ["none", "some", "ok", "err"]
                            .iter()
                            .position(|l| *l == label)
                            .ok_or_else(|| self.err("variant cases are none/some or ok/err"))?;
                        let binder = if at == 0 {
                            None
                        } else {
                            self.expect("(")?;
                            let n = self.name()?;
                            self.expect(")")?;
                            Some(n)
                        };
                        self.expect("=>")?;
                        let t = self.tactic()?;
                        self.expect(";")?;
                        if slots[at].replace((binder, t)).is_some() {
                            return Err(self.err("duplicate variant case"));
                        }
                    }
                    let [none, some, ok, err] = slots;
                    let t = match (none, some, ok, err) {
                        (Some((_, a)), Some((Some(v), c)), None, None) => Tactic::Variants {
                            variable,
                            names: vec![v],
                            first: Box::new(a),
                            second: Box::new(c),
                        },
                        (None, None, Some((Some(v), a)), Some((Some(e), c))) => Tactic::Variants {
                            variable,
                            names: vec![v, e],
                            first: Box::new(a),
                            second: Box::new(c),
                        },
                        _ => return Err(self.err("variant cases need none and some, or ok and err")),
                    };
                    self.depth -= 1;
                    return Ok(t);
                }
                let mut on_true = None;
                let mut on_false = None;
                for _ in 0..2 {
                    let flag = self.take();
                    self.expect("=>")?;
                    let t = self.tactic()?;
                    self.expect(";")?;
                    let slot = match flag.as_str() {
                        "true" => &mut on_true,
                        "false" => &mut on_false,
                        _ => return Err(self.err("cases branches are true and false")),
                    };
                    if slot.replace(t).is_some() {
                        return Err(self.err("duplicate cases branch"));
                    }
                }
                self.expect("}")?;
                Tactic::Cases {
                    condition,
                    on_true: Box::new(on_true.ok_or("missing true branch")?),
                    on_false: Box::new(on_false.ok_or("missing false branch")?),
                }
            }
            "induction" => {
                let variable = self.name()?;
                let mut generalizing = vec![];
                if self.eat("generalizing") {
                    self.expect("(")?;
                    loop {
                        generalizing.push(self.name()?);
                        if self.eat(")") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                let mut names = vec![];
                let mut base = Tactic::Normalize;
                let mut step = Tactic::Normalize;
                if self.eat("{") {
                    while !self.eat("}") {
                        let case = self.name()?;
                        match case.as_str() {
                            "nil" | "zero" => {
                                self.expect("=>")?;
                                base = self.tactic()?;
                            }
                            "succ" => {
                                self.expect("(")?;
                                names.push(self.name()?);
                                self.expect(")")?;
                                self.expect("=>")?;
                                step = self.tactic()?;
                            }
                            "cons" => {
                                self.expect("(")?;
                                names.push(self.name()?);
                                self.expect(",")?;
                                names.push(self.name()?);
                                self.expect(")")?;
                                self.expect("=>")?;
                                step = self.tactic()?;
                            }
                            _ => return Err(self.err("induction cases are nil/cons(head, tail) or zero/succ(previous)")),
                        }
                        self.expect(";")?;
                    }
                }
                Tactic::Induction {
                    variable,
                    generalizing,
                    names,
                    base: Box::new(base),
                    step: Box::new(step),
                }
            }
            "use" => {
                let law = self.name()?;
                let types = if self.peek() == "<" {
                    self.type_arguments()?
                } else {
                    vec![]
                };
                let args = self.args()?;
                let mut premises = vec![];
                let mut assumptions = vec![];
                let mut exact = false;
                loop {
                    if self.eat("requires") {
                        premises = self.tactics()?;
                    } else if self.eat("assuming") {
                        assumptions = self.tactics()?;
                    } else if self.eat("exactly") {
                        exact = true;
                    } else {
                        break;
                    }
                }
                Tactic::Use {
                    law,
                    types,
                    args,
                    premises,
                    assumptions,
                    exact,
                }
            }
            "assumption" => {
                let name = self.name()?;
                let args = self.args()?;
                let mut premises = vec![];
                let mut exact = false;
                loop {
                    if self.eat("requires") {
                        premises = self.tactics()?;
                    } else if self.eat("exactly") {
                        exact = true;
                    } else {
                        break;
                    }
                }
                Tactic::Assumption {
                    name,
                    args,
                    premises,
                    exact,
                }
            }
            "assert" => {
                let (from, to) = match self.expr(0)? {
                    Expr::Binary(op, a, b) if op == "==" => (*a, *b),
                    _ => return Err(self.err("assert takes an equality")),
                };
                self.expect("by")?;
                let premise = self.tactic()?;
                self.expect("then")?;
                let body = self.tactic()?;
                Tactic::Assert {
                    from,
                    to,
                    premise: Box::new(premise),
                    body: Box::new(body),
                }
            }
            "order" => {
                let atoms = self.args()?;
                self.expect("then")?;
                let body = self.tactic()?;
                Tactic::Order {
                    atoms,
                    body: Box::new(body),
                }
            }
            other => return Err(format!("unknown proof tactic {other}")),
        };
        self.depth -= 1;
        Ok(t)
    }
}

#[cfg(test)]
mod generated_name_tests {
    use super::*;

    #[test]
    fn locals_skip_exact_names_even_when_a_collision_follows_the_use() {
        let mut p = parser(
            "name __ink_local_2 __ink_local_0 __ink_local_0 __ink_local_1a",
            [],
            false,
        )
        .unwrap();
        assert_eq!(p.fresh_name(), "__ink_local_1");
        assert_eq!(p.fresh_name(), "__ink_local_3");
    }

    #[test]
    fn application_and_loop_collisions_still_report_their_original_errors() {
        let mut p = parser("__ink_application_test_0 __ink_loop_test_0", [], false).unwrap();
        p.application_prefix = "test".into();
        assert!(p
            .application("A".into(), vec![])
            .unwrap_err()
            .contains("generated application name collision"));
        assert!(p
            .loop_record(vec![])
            .unwrap_err()
            .contains("generated loop state collision"));
    }

    #[test]
    fn the_index_matches_a_scan_before_and_after_splitting_a_token() {
        let mut p = parser(
            ">= __ink_local_1 __ink_loop_x_5 __ink_application_y_0",
            [],
            false,
        )
        .unwrap();
        for _ in 0..2 {
            for prefix in ["local", "loop_x", "application_y"] {
                for id in 0..17 {
                    let name = format!("__ink_{prefix}_{id}");
                    assert_eq!(
                        p.generated_name_in_source(&name),
                        p.ts.iter().any(|t| t.text == name)
                    );
                }
            }
            if p.peek() == ">=" {
                p.expect(">").unwrap();
            }
        }
    }
}
