//! Versioned executable program representation, shared by source parsing,
//! semantic checking, reference execution and lowering. No optimisation laws.
use crate::LangResult;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Type {
    U64,
    U32,
    I32,
    F32,
    F64,
    Vector(Box<Type>, u8),
    Int,
    Unit,
    String,
    Bool,
    List(Box<Type>),
    Buffer(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    Table(Box<Type>, Box<Type>),
    Named(String),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Expr {
    Num(u64),
    Float(u32),
    Double(u64),
    Neg(Box<Expr>),
    // Box annotations to preserve the compact v1 Expr stack footprint.
    Let(String, Option<Box<Type>>, Box<Expr>, Box<Expr>),
    Bool(bool),
    Var(String),
    Binary(String, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    Lambda(String, Box<Expr>),
    String(String),
    Unit,
    Field(Box<Expr>, String),
    Record(String, Vec<(String, Expr)>),
    Try(Box<Expr>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Statement {
    Let(String, Option<Type>, Expr),
    Return(Expr),
    If(Expr, Vec<Statement>, Vec<Statement>),
    Emit(String, Expr),
    Expr(Expr),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum ActionKind {
    Change,
    Query,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub name: String,
    pub kind: ActionKind,
    pub params: Vec<(String, Type)>,
    pub result: Type,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub emits: Vec<String>,
    pub body: Vec<Statement>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingDecl {
    pub name: String,
    pub ty: Type,
    pub value: Expr,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Function {
    pub name: String,
    pub params: Vec<(String, Type)>,
    pub result: Type,
    pub body: Expr,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rewrite {
    pub name: String,
    pub params: Vec<(String, Type)>,
    pub from: Expr,
    pub to: Expr,
    pub tactic: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub module: String,
    pub functions: Vec<Function>,
    pub rules: Vec<Rewrite>,
    pub ids: Vec<String>,
    pub records: std::collections::BTreeMap<String, Vec<(String, Type)>>,
    pub enums: std::collections::BTreeMap<String, Vec<String>>,
    pub states: Vec<BindingDecl>,
    pub keeps: Vec<BindingDecl>,
    pub events: std::collections::BTreeMap<String, Type>,
    pub actions: Vec<Action>,
    /// Immutable typed initial rows; part of program meaning, not removable proof metadata.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub frozen: crate::frozen::Bindings,
    #[serde(default, skip_serializing_if = "crate::termination::Declarations::is_empty")]
    pub termination: crate::termination::Declarations,
    #[serde(default, skip_serializing_if = "crate::contracts::Contracts::is_empty")]
    pub contracts: crate::contracts::Contracts,
}

/// This version fixes the executable representation and its current semantics,
/// not the larger proposed language or a proof of the Rust implementation.
pub const PRIMITIVE_SEMANTICS: &str = "ink-executable-core-v11";
pub const CANONICAL_FLOAT_SEMANTICS: &str = "ink-executable-core-v7";
pub const CONTROL_SEMANTICS: &str = "ink-executable-core-v6";
pub const SEMANTICS: &str = "ink-executable-core-v1";
pub const COMPUTE_SEMANTICS: &str = "ink-executable-core-v2";
pub const LOCAL_SEMANTICS: &str = "ink-executable-core-v3";
pub const EXACT_FLOAT_SEMANTICS: &str = CANONICAL_FLOAT_SEMANTICS;
pub const VALUE_SEMANTICS: &str = "ink-executable-core-v8";
pub const CONTRACT_SEMANTICS: &str = "ink-executable-core-v10";
pub const VALUE_INVARIANT_SEMANTICS: &str = "ink-executable-core-v11";
pub const MEASURE_SEMANTICS: &str = "ink-executable-core-v12";
pub const BORROW_RANGE_SEMANTICS: &str = "ink-executable-core-v13";
pub const FROZEN_STATE_SEMANTICS: &str = "ink-executable-core-v14";
pub const BINARY64_SEMANTICS: &str = "ink-executable-core-v15";
pub const WORD_CONVERSION_SEMANTICS: &str = "ink-executable-core-v11";
pub const BULK_BUFFER_SEMANTICS: &str = "ink-executable-core-v9";
pub const PARALLEL_SEMANTICS: &str = "ink-executable-core-v5";
pub const SEQUENCE_SEMANTICS: &str = "ink-executable-core-v4";
/// Limit for the canonical executable, independent of source and snapshot sizes.
pub const MAX_BYTES: usize = 256_000_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireModule {
    schema: u32,
    semantics: String,
    program: Program,
}

// Check the size of the actual canonical encoding. Large applications need its
// identity at admission even when the caller never requests the encoded bytes.
fn canonical_identity(wire: &WireModule, limit: usize) -> LangResult<String> {
    use sha2::{Digest, Sha256};
    use std::io::{self, BufWriter, Write};

    struct Sink {
        remaining: usize,
        hash: Sha256,
    }
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.remaining = self.remaining.checked_sub(bytes.len()).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "core module exceeds byte limit")
            })?;
            self.hash.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut sink = Sink { remaining: limit, hash: Sha256::new() };
    {
        // Coalesce serde_json's short writes before feeding the digest.
        let mut out = BufWriter::new(&mut sink);
        serde_json::to_writer(&mut out, wire).map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
    Ok(format!("{:x}", sink.hash.finalize()))
}

/// Constructed only after bounded structural, type, effect and dependency checks.
/// Executable IR contains no inline proof-authoring/optimisation directives.
#[derive(Clone, Debug)]
pub struct CheckedModule(Arc<WireModule>, String);

// New fixed value operations have an explicit execution version. Surface forms
// that elaborate entirely into older meanings retain those older versions.
fn value_domain(p: &Program) -> bool {
    fn callback(
        e: &Expr,
        inputs: &[Type],
        env: &crate::check::Env,
        p: &Program,
        want: Option<&Type>,
        pure: bool,
    ) -> bool {
        let mut local = env.clone();
        let mut body = e;
        for t in inputs {
            let Expr::Lambda(n, b) = body else {
                return false;
            };
            local.insert(n.clone(), t.clone());
            body = b;
        }
        expr(body, &local, p, want, pure)
    }
    fn expr(
        e: &Expr,
        env: &crate::check::Env,
        p: &Program,
        want: Option<&Type>,
        pure: bool,
    ) -> bool {
        match e {
            Expr::Call(n, args) => {
                if crate::word::primitive(n) || n == "foldl" {
                    return true;
                }
                if pure && n == "count" && want != Some(&Type::U64) {
                    return true;
                }
                if pure
                    && ["sum", "foldr"].contains(&n.as_str())
                    && crate::check::infer_context(e, env, p, want)
                        .is_ok_and(|t| !crate::check::is_number(&t))
                {
                    return true;
                }
                if n == "list"
                    || (!pure && n == "choose")
                    || (pure
                        && [
                            "Int",
                            "Some",
                            "Ok",
                            "Err",
                            "checked_add",
                            "checked_sub",
                            "checked_mul",
                        ]
                        .contains(&n.as_str()))
                {
                    return true;
                }
                if pure && ["repeat", "repeat_until", "foldr", "parallel_map"].contains(&n.as_str())
                {
                    let result = crate::check::infer_context(e, env, p, want).ok();
                    let inputs = if n == "foldr" {
                        crate::check::infer(&args[0], env, p)
                            .ok()
                            .and_then(|t| match t {
                                Type::List(inner) => Some(*inner),
                                _ => None,
                            })
                    } else if n == "parallel_map" {
                        crate::check::infer(&args[0], env, p)
                            .ok()
                            .and_then(|t| match t {
                                Type::List(inner) => Some(*inner),
                                _ => None,
                            })
                    } else {
                        Some(Type::U32)
                    };
                    if let (Some(input), Some(result)) = (inputs, result) {
                        let output = match &result {
                            Type::List(inner) if n == "parallel_map" => inner.as_ref(),
                            _ => &result,
                        };
                        let sig = if n == "parallel_map" {
                            vec![Type::U32, input]
                        } else {
                            vec![input, result.clone()]
                        };
                        if callback(args.last().unwrap(), &sig, env, p, Some(output), pure) {
                            return true;
                        }
                        if n == "repeat_until"
                            && callback(
                                &args[2],
                                &[result.clone()],
                                env,
                                p,
                                Some(&Type::Bool),
                                pure,
                            )
                        {
                            return true;
                        }
                    }
                }
                let f = p.functions.iter().find(|f| &f.name == n);
                args.iter().enumerate().any(|(i, a)| {
                    expr(
                        a,
                        env,
                        p,
                        f.and_then(|f| f.params.get(i).map(|(_, t)| t)),
                        pure,
                    )
                })
            }
            Expr::String(_) | Expr::Unit => false,
            Expr::Var(n) => pure && n == "None",
            Expr::Field(x, _) => {
                pure && matches!(x.as_ref(), Expr::Var(n) if p.enums.contains_key(n))
                    || expr(x, env, p, None, pure)
            }
            Expr::Let(n, t, a, b) => {
                if !pure {
                    return true;
                }
                let ty = crate::check::infer_context(a, env, p, t.as_deref()).ok();
                let mut local = env.clone();
                if let Some(t) = &ty {
                    local.insert(n.clone(), t.clone());
                }
                expr(a, env, p, ty.as_ref(), pure) || expr(b, &local, p, want, pure)
            }
            Expr::Num(_) => pure && want == Some(&Type::Int),
            Expr::Binary(_, a, b) => {
                let context = want
                    .filter(|t| crate::check::is_numeric_value(t))
                    .cloned()
                    .or_else(|| crate::check::hint(a, env, p))
                    .or_else(|| crate::check::hint(b, env, p));
                let at = crate::check::infer_context(a, env, p, context.as_ref()).ok();
                pure && at.as_ref().is_some_and(|t| {
                    !matches!(
                        t,
                        Type::U32 | Type::U64 | Type::I32 | Type::F32 | Type::Bool
                    )
                }) || expr(a, env, p, at.as_ref(), pure)
                    || expr(b, env, p, at.as_ref(), pure)
            }
            Expr::Method(x, method, args) => {
                if method == "fold" {
                    return true;
                }
                if pure
                    && crate::check::infer(x, env, p)
                        .is_ok_and(|t| matches!(t, Type::Option(_) | Type::Result(..)))
                {
                    return true;
                }
                if pure {
                    if let Ok(Type::List(inner)) = crate::check::infer(x, env, p) {
                        let output = match want {
                            Some(Type::List(t)) => Some(t.as_ref()),
                            _ => None,
                        };
                        let inputs = match method.as_str() {
                            "map" | "filter" => vec![*inner],
                            "map_indexed" => vec![Type::U32, *inner],
                            "zip" => crate::check::infer(&args[0], env, p)
                                .ok()
                                .and_then(|t| match t {
                                    Type::List(other) => Some(vec![*inner, *other]),
                                    _ => None,
                                })
                                .unwrap_or_default(),
                            _ => vec![],
                        };
                        if !inputs.is_empty()
                            && callback(
                                args.last().unwrap(),
                                &inputs,
                                env,
                                p,
                                if method == "filter" {
                                    Some(&Type::Bool)
                                } else {
                                    output
                                },
                                pure,
                            )
                        {
                            return true;
                        }
                    }
                }
                expr(x, env, p, None, pure) || args.iter().any(|a| expr(a, env, p, None, pure))
            }
            Expr::Neg(x) => {
                pure && crate::check::infer_context(e, env, p, want).is_ok_and(|t| t == Type::Int)
                    || expr(x, env, p, want, pure)
            }
            Expr::Lambda(_, x) | Expr::Try(x) => expr(x, env, p, want, pure),
            Expr::Record(n, fields) => fields.iter().any(|(name, e)| {
                expr(
                    e,
                    env,
                    p,
                    p.records
                        .get(n)
                        .and_then(|fs| fs.iter().find(|(f, _)| f == name).map(|(_, t)| t)),
                    pure,
                )
            }),
            _ => false,
        }
    }
    fn block(xs: &[Statement], p: &Program) -> bool {
        xs.iter().any(|s| match s {
            Statement::Let(_, _, e)
            | Statement::Return(e)
            | Statement::Emit(_, e)
            | Statement::Expr(e) => expr(e, &Default::default(), p, None, false),
            Statement::If(c, a, b) => {
                expr(c, &Default::default(), p, None, false) || block(a, p) || block(b, p)
            }
        })
    }
    fn shadows(xs: &[Statement], mut names: std::collections::BTreeSet<String>) -> bool {
        for s in xs {
            match s {
                Statement::Let(n, _, _) => {
                    if !names.insert(n.clone()) {
                        return true;
                    }
                }
                Statement::If(_, a, b) => {
                    if shadows(a, names.clone()) || shadows(b, names.clone()) {
                        return true;
                    }
                }
                _ => (),
            }
        }
        false
    }
    p.functions.iter().any(|f| {
        expr(
            &f.body,
            &f.params.iter().cloned().collect(),
            p,
            Some(&f.result),
            true,
        )
    }) || p.actions.iter().any(|a| {
        block(&a.body, p) || shadows(&a.body, a.params.iter().map(|(n, _)| n.clone()).collect())
    }) || p
        .keeps
        .iter()
        .any(|k| expr(&k.value, &Default::default(), p, Some(&k.ty), false))
}

fn primitive_needed(p: &Program) -> bool {
    let mut found=false;
    let mut visit=|e:&Expr|crate::analysis::walk(e,|x|found |= matches!(x,Expr::Call(n,_) if crate::primitives::primitive(n)));
    for f in &p.functions {visit(&f.body);}
    for s in p.states.iter().chain(&p.keeps) {visit(&s.value);}
    let mut statements:Vec<_>=p.actions.iter().flat_map(|a|&a.body).collect();
    while let Some(s)=statements.pop(){match s {
        Statement::Let(_,_,e)|Statement::Return(e)|Statement::Emit(_,e)|Statement::Expr(e)=>visit(e),
        Statement::If(e,a,b)=>{visit(e);statements.extend(a);statements.extend(b);}
    }}
    found
}

fn bulk_buffer_needed(p: &Program) -> bool {
    let mut found = false;
    let mut visit = |e: &Expr| {
        crate::analysis::walk(e, |e| {
            found |= matches!(e, Expr::Method(_, name, _) if name == "fill_range" || name == "copy_within");
        })
    };
    for f in &p.functions {
        visit(&f.body);
    }
    for s in p.states.iter().chain(&p.keeps) {
        visit(&s.value);
    }
    let mut statements: Vec<_> = p.actions.iter().flat_map(|a| &a.body).collect();
    while let Some(s) = statements.pop() {
        match s {
            Statement::Let(_, _, e)
            | Statement::Return(e)
            | Statement::Emit(_, e)
            | Statement::Expr(e) => visit(e),
            Statement::If(e, yes, no) => {
                visit(e);
                statements.extend(yes);
                statements.extend(no);
            }
        }
    }
    found
}

fn borrow_range_needed(p:&Program)->bool {
    let mut found=false;
    let mut visit=|e:&Expr|crate::analysis::walk(e,|e|found|=matches!(e,Expr::Method(_,n,_) if n=="borrow_range"));
    for f in &p.functions {visit(&f.body);}
    for b in p.states.iter().chain(&p.keeps) {visit(&b.value);}
    let mut blocks:Vec<_>=p.actions.iter().map(|a|a.body.as_slice()).collect();
    while let Some(block)=blocks.pop() {for statement in block {match statement {
        Statement::If(e,a,b)=>{visit(e);blocks.extend([a.as_slice(),b.as_slice()]);}
        Statement::Let(_,_,e)|Statement::Expr(e)|Statement::Return(e)|Statement::Emit(_,e)=>visit(e),
    }}}
    found
}
fn word_conversion_needed(p: &Program) -> bool {
    let mut found = false;
    let mut visit = |e: &Expr| {
        crate::analysis::walk(e, |e| {
            found |= matches!(e, Expr::Call(name, _) if crate::word::conversion(name).is_some());
        })
    };
    for f in &p.functions {
        visit(&f.body);
    }
    for s in p.states.iter().chain(&p.keeps) {
        visit(&s.value);
    }
    let mut statements: Vec<_> = p.actions.iter().flat_map(|a| &a.body).collect();
    while let Some(s) = statements.pop() {
        match s {
            Statement::Let(_, _, e)
            | Statement::Return(e)
            | Statement::Emit(_, e)
            | Statement::Expr(e) => visit(e),
            Statement::If(e, yes, no) => {
                visit(e);
                statements.extend(yes);
                statements.extend(no);
            }
        }
    }
    found
}

impl CheckedModule {
    pub fn from_source(program: Program) -> LangResult<Self> {
        Self::admit(program, None).map(|(module, _)| module)
    }
    /// Admit an edited program. Only a previously admitted, immutable module
    /// can witness the type of an unchanged pure body in an equivalent type
    /// environment. The count is informational and has no authority on input.
    pub fn recheck(&self, program: Program) -> LangResult<(Self, usize)> {
        Self::admit(program, Some(self))
    }
    fn admit(program: Program, previous: Option<&Self>) -> LangResult<(Self, usize)> {
        let (extended, sequence) = validate(&program)?;
        let local = crate::local_collections::needed(&program);
        let reused = match previous {
            Some(old) => crate::check::check_edit(&program, old)?,
            None => {
                crate::check::check(&program)?;
                0
            }
        };
        crate::frozen::check(&program)?;
        let wire = WireModule {
            schema: 1,
            semantics: if crate::float64::needed(&program) {
                BINARY64_SEMANTICS
            } else if !program.frozen.is_empty() {
                FROZEN_STATE_SEMANTICS
            } else if borrow_range_needed(&program) {
                BORROW_RANGE_SEMANTICS
            } else if !program.termination.is_empty() {
                MEASURE_SEMANTICS
            } else if !program.contracts.value_invariants.is_empty() || primitive_needed(&program) || word_conversion_needed(&program) {
                VALUE_INVARIANT_SEMANTICS
            } else if !program.contracts.is_empty() || program.actions.iter().any(|a| a.kind==ActionKind::Change && !matches!(a.result,Type::Result(..))) {
                CONTRACT_SEMANTICS
            } else if bulk_buffer_needed(&program) {
                BULK_BUFFER_SEMANTICS
            } else if value_domain(&program) {
                VALUE_SEMANTICS
            } else if canonical_float_needed(&program) {
                CANONICAL_FLOAT_SEMANTICS
            } else if control_needed(&program) {
                CONTROL_SEMANTICS
            } else if crate::recursion::needed(&program) {
                PARALLEL_SEMANTICS
            } else if sequence {
                SEQUENCE_SEMANTICS
            } else if local {
                LOCAL_SEMANTICS
            } else if extended {
                COMPUTE_SEMANTICS
            } else {
                SEMANTICS
            }
            .into(),
            program,
        };
        let identity = canonical_identity(&wire, MAX_BYTES)?;
        let module = Self(Arc::new(wire), identity);
        crate::contracts::check(&module)?;
        crate::protocol::check_source(&module)?;
        Ok((module, reused))
    }

    pub fn from_bytes(bytes: &[u8]) -> LangResult<Self> {
        if bytes.len() > MAX_BYTES {
            return Err("core module exceeds byte limit".into());
        }
        let wire: WireModule = crate::bounded_json::decode_source(bytes)
            .map_err(|e| format!("invalid core module: {e}"))?;
        if wire.schema != 1
            || ![
                SEMANTICS,
                COMPUTE_SEMANTICS,
                LOCAL_SEMANTICS,
                SEQUENCE_SEMANTICS,
                PARALLEL_SEMANTICS,
                CONTROL_SEMANTICS,
                CANONICAL_FLOAT_SEMANTICS,
                VALUE_SEMANTICS,
                BULK_BUFFER_SEMANTICS,
                CONTRACT_SEMANTICS,
                VALUE_INVARIANT_SEMANTICS,
                MEASURE_SEMANTICS,
                BORROW_RANGE_SEMANTICS,
                FROZEN_STATE_SEMANTICS,
                BINARY64_SEMANTICS,
                WORD_CONVERSION_SEMANTICS,
            ]
            .contains(&wire.semantics.as_str())
        {
            return Err("incompatible executable core semantics".into());
        }
        let checked = Self::from_source(wire.program)?;
        if checked.semantics() != wire.semantics {
            return Err("incorrect executable semantics version".into());
        }
        Ok(checked)
    }

    pub fn semantics(&self) -> &str {
        &self.0.semantics
    }

    pub fn program(&self) -> &Program {
        &self.0.program
    }

    pub fn into_program(self) -> Program {
        // Most lowerings only need a shared view. Give an editor its own
        // copy only when another consumer still holds the checked program.
        Arc::unwrap_or_clone(self.0).program
    }

    /// Compact declaration-order JSON; named maps are BTreeMaps. The format is
    /// versioned. Source whitespace and object-property order are not identities.
    pub fn bytes(&self) -> LangResult<Vec<u8>> {
        Self::encode(&self.0)
    }

    /// The same executable image used by the wire reader, including deep
    /// function bodies. The planning CLI embeds this as a JSON object.
    pub fn json(&self) -> LangResult<serde_json::Value> {
        crate::bounded_json::decode_source(&self.bytes()?)
    }

    fn encode(wire: &WireModule) -> LangResult<Vec<u8>> {
        let bytes = serde_json::to_vec(wire).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("core module exceeds byte limit".into());
        }
        Ok(bytes)
    }

    pub fn identity(&self) -> LangResult<String> {
        Ok(self.1.clone())
    }

    pub fn pure_program(&self) -> LangResult<&Program> {
        let p = self.program();
        if !p.states.is_empty()
            || !p.keeps.is_empty()
            || !p.actions.is_empty()
            || !p.events.is_empty()
            || !p.ids.is_empty()
            || !p.enums.is_empty()
        {
            return Err(
                "pure core execution excludes stateful declarations; use the stateful backend"
                    .into(),
            );
        }
        Ok(p)
    }
}

struct Bounds {
    remaining: usize,
    extended: bool,
    sequence: bool,
}
/// Lexical expressions include the continuations generated by `for`, match,
/// record updates and callback specialization. The source wire reader accounts
/// separately for the JSON containers used to encode each expression.
/// This and the bounds below are for an ordinary thread; see [`crate::nesting::limit`].
pub const MAX_EXPRESSION_DEPTH: usize = 128;
/// Only a sequential prefix at function entry can use the extra allowance.
/// Its deepest body is bounded by 128 leading lets and 24 expression edges.
pub const MAX_LEADING_BINDINGS: usize = 128;
const LEADING_VALUE_DEPTH: usize = 24;
// The action and type transports retain their independent structural limits.
const MAX_TYPE_DEPTH: usize = 32;
const MAX_STATEMENT_DEPTH: usize = 32;
const NESTING_ERROR: &str = "executable core nesting limit exceeded";
const LEADING_ERROR: &str = "executable core leading binding limit exceeded";
const MAX_BODY_DIAGNOSTICS: usize = 16;

impl Bounds {
    fn step(&mut self, depth: usize) -> LangResult<()> {
        if depth > crate::nesting::limit(MAX_EXPRESSION_DEPTH) {
            return Err(NESTING_ERROR.into());
        }
        if self.remaining == 0 {
            return Err("executable core structure size limit exceeded".into());
        }
        self.remaining -= 1;
        Ok(())
    }
    fn name(&mut self, n: &str) -> LangResult<()> {
        self.step(0)?;
        if n.len() > 128
            || n.is_empty()
            || !n
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
        {
            return Err(format!("invalid core identifier {n:?}"));
        }
        Ok(())
    }
    fn ty(&mut self, t: &Type, d: usize) -> LangResult<()> {
        self.type_at(t, d, 0)
    }
    fn type_at(&mut self, t: &Type, d: usize, level: usize) -> LangResult<()> {
        if level > crate::nesting::limit(MAX_TYPE_DEPTH) {
            return Err(NESTING_ERROR.into());
        }
        self.step(d)?;
        match t {
            Type::I32 | Type::F32 => {
                self.extended = true;
                Ok(())
            }
            Type::Vector(t, n) => {
                self.extended = true;
                if !(2..=4).contains(n) || !matches!(**t, Type::U32 | Type::I32 | Type::F32) {
                    return Err("vectors require 2–4 32-bit numeric components".into());
                }
                self.type_at(t, d + 1, level + 1)
            }
            Type::Unknown => Err("unresolved type in executable core".into()),
            Type::Named(n) => self.name(n),
            Type::List(t) | Type::Buffer(t) | Type::Option(t) => self.type_at(t, d + 1, level + 1),
            Type::Result(a, b) | Type::Map(a, b) | Type::Table(a, b) => {
                self.type_at(a, d + 1, level + 1)?;
                self.type_at(b, d + 1, level + 1)
            }
            _ => Ok(()),
        }
    }
    /// An outer sequence is evaluated iteratively. Keep charging every
    /// structural step and checking every name, annotation and initializer.
    /// Beyond the ordinary depth allowance, only shallow values are accepted.
    /// Never restart this allowance inside a nested expression or proof.
    fn function_body(&mut self, mut body: &Expr) -> LangResult<()> {
        let mut bindings = 0;
        let mut depth = 0;
        while let Expr::Let(name, annotation, initial, next) = body {
            if bindings == crate::nesting::limit(MAX_LEADING_BINDINGS) {
                return Err(LEADING_ERROR.into());
            }
            self.step(depth)?;
            self.extended = true;
            self.name(name)?;
            bindings += 1;
            depth = bindings.min(crate::nesting::limit(MAX_EXPRESSION_DEPTH - LEADING_VALUE_DEPTH));
            if let Some(t) = annotation {
                self.ty(t, depth)?;
            }
            self.expr(initial, depth)?;
            body = next;
        }
        self.expr(body, depth)
    }
    fn expr(&mut self, e: &Expr, d: usize) -> LangResult<()> {
        self.step(d)?;
        match e {
            Expr::Double(bits) => {
                self.extended = true;
                if !f64::from_bits(*bits).is_finite() {
                    return Err("non-finite binary64 literal".into());
                }
                Ok(())
            }
            Expr::Float(bits) => {
                self.extended = true;
                if !f32::from_bits(*bits).is_finite() {
                    return Err("non-finite float literal".into());
                }
                Ok(())
            }
            Expr::Neg(e) => {
                self.extended = true;
                self.expr(e, d + 1)
            }
            Expr::Let(n, t, a, b) => {
                self.extended = true;
                self.name(n)?;
                if let Some(t) = t {
                    self.ty(t, d + 1)?;
                }
                self.expr(a, d + 1)?;
                self.expr(b, d + 1)
            }
            Expr::Var(n) => self.name(n),
            Expr::Binary(_, a, b) => {
                self.expr(a, d + 1)?;
                self.expr(b, d + 1)
            }
            Expr::Call(n, args) => {
                if ["repeat", "vec2", "vec3", "vec4", "quot_or", "rem_or"].contains(&n.as_str()) {
                    self.extended = true;
                }
                self.name(n)?;
                for a in args {
                    self.expr(a, d + 1)?;
                }
                Ok(())
            }
            Expr::Method(e, n, args) => {
                self.sequence |= n == "concat";
                if ["zip", "map_indexed", "at_or", "scan", "sort"].contains(&n.as_str()) {
                    self.extended = true;
                }
                self.name(n)?;
                self.expr(e, d + 1)?;
                for a in args {
                    self.expr(a, d + 1)?;
                }
                Ok(())
            }
            Expr::Lambda(n, e) | Expr::Field(e, n) => {
                self.name(n)?;
                self.expr(e, d + 1)
            }
            Expr::Record(n, fields) => {
                self.name(n)?;
                for (n, e) in fields {
                    self.name(n)?;
                    self.expr(e, d + 1)?;
                }
                Ok(())
            }
            Expr::Try(e) => self.expr(e, d + 1),
            Expr::String(s) if s.len() > 1_000_000 => {
                Err("core string literal exceeds byte limit".into())
            }
            _ => Ok(()),
        }
    }
    fn statements(&mut self, body: &[Statement], d: usize) -> LangResult<()> {
        for statement in body {
            if d > crate::nesting::limit(MAX_STATEMENT_DEPTH) {
                return Err(NESTING_ERROR.into());
            }
            self.step(d)?;
            match statement {
                Statement::Let(n, t, e) => {
                    self.name(n)?;
                    if let Some(t) = t {
                        self.ty(t, d + 1)?;
                    }
                    self.expr(e, d + 1)?;
                }
                Statement::Return(e) | Statement::Expr(e) => self.expr(e, d + 1)?,
                Statement::Emit(n, e) => {
                    self.name(n)?;
                    self.expr(e, d + 1)?;
                }
                Statement::If(e, a, b) => {
                    self.expr(e, d + 1)?;
                    self.statements(a, d + 1)?;
                    self.statements(b, d + 1)?;
                }
            }
        }
        Ok(())
    }
    fn params(&mut self, params: &[(String, Type)]) -> LangResult<()> {
        if params.len() > 128 {
            return Err("core parameter limit exceeded".into());
        }
        for (n, t) in params {
            self.name(n)?;
            self.ty(t, 0)?;
        }
        Ok(())
    }
}

/// Reuse executable value budgets before external tools enter recursive typing.
pub(crate) fn validate_value_groups<'a>(
    groups: impl IntoIterator<Item = (&'a [(String, Type)], Vec<&'a Expr>)>,
) -> LangResult<()> {
    let mut bounds = Bounds {
        remaining: 100_000,
        extended: false,
        sequence: false,
    };
    for (params, expressions) in groups {
        bounds.params(params)?;
        for expression in expressions {
            bounds.expr(expression, 0)?;
        }
    }
    Ok(())
}

// The linker combines many independently checked modules into a single
// program. Count their declarations separately from the shared body budget,
// serialized byte limit and per-expression depth checks below.
pub const MAX_DECLARATIONS: usize = 131_072;
// The total includes linked application and engine modules. Each value still
// shares the existing nesting bound enforced by Bounds::step.
const MAX_EXECUTABLE_STRUCTURE: usize = 8_192_000;

pub(crate) fn validate(p: &Program) -> LangResult<(bool, bool)> {
    if !p.rules.is_empty() {
        return Err(
            "executable core excludes inline rewrites; supply an external proof package".into(),
        );
    }
    if p.functions.len()
        + p.actions.len()
        + p.states.len()
        + p.keeps.len()
        + p.ids.len()
        + p.records.len()
        + p.enums.len()
        + p.events.len()
        > MAX_DECLARATIONS
    {
        return Err("core declaration limit exceeded".into());
    }
    let mut b = Bounds {
        remaining: MAX_EXECUTABLE_STRUCTURE,
        extended: false,
        sequence: false,
    };
    if !p.module.is_empty() {
        b.name(&p.module)?;
    }
    // A local depth failure doesn't exhaust the module's shared work budget.
    // Report other affected declarations in the same bounded pass. Never
    // descend into a rejected body again or continue past a global failure.
    let mut failures = Vec::new();
    for f in &p.functions {
        b.name(&f.name)?;
        b.params(&f.params)?;
        b.ty(&f.result, 0)?;
        if let Err(why) = b.function_body(&f.body) {
            failures.push(format!("{why} in function {}", f.name));
            if !matches!(why.as_str(), NESTING_ERROR | LEADING_ERROR)
                || failures.len() == MAX_BODY_DIAGNOSTICS
            {
                return Err(failures.join("\n"));
            }
            continue;
        }
        fn new_record_expr(e: &Expr) -> bool {
            match e {
                Expr::Record(..) | Expr::Field(..) => true,
                Expr::Binary(_, a, b) => new_record_expr(a) || new_record_expr(b),
                Expr::Call(_, a) => a.iter().any(new_record_expr),
                Expr::Method(x, _, a) => new_record_expr(x) || a.iter().any(new_record_expr),
                Expr::Lambda(_, b) => new_record_expr(b),
                _ => false,
            }
        }
        b.extended |= new_record_expr(&f.body);
    }
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }
    for n in &p.ids {
        b.name(n)?;
    }
    for (n, fields) in &p.records {
        b.name(n)?;
        b.params(fields)?;
    }
    for (name, measure) in &p.termination.measures {
        b.name(name)?;
        b.expr(measure,0)?;
    }
    for (name, predicate) in &p.contracts.value_invariants {
        b.name(name)?;
        b.expr(predicate, 0)?;
    }
    for (ty, constructor) in &p.contracts.value_constructors {
        b.name(ty)?;
        b.name(constructor)?;
    }
    for (name,ty) in &p.contracts.value_validators { b.name(name)?; b.ty(ty,0)?; }
    for (name, spec) in &p.contracts.inferred {
        b.name(name)?;
        b.params(&spec.params)?;
        b.ty(&spec.result, 0)?;
        for predicate in spec.requires.iter().chain(&spec.ensures) { b.expr(predicate, 0)?; }
    }
    for (n, variants) in &p.enums {
        b.name(n)?;
        for v in variants {
            b.name(v)?;
        }
    }
    for (n, t) in &p.events {
        b.name(n)?;
        b.ty(t, 0)?;
    }
    for declaration in p.states.iter().chain(&p.keeps) {
        b.name(&declaration.name)?;
        b.ty(&declaration.ty, 0)?;
        b.expr(&declaration.value, 0)?;
    }
    for a in &p.actions {
        b.name(&a.name)?;
        b.params(&a.params)?;
        b.ty(&a.result, 0)?;
        for n in a.reads.iter().chain(&a.writes).chain(&a.emits) {
            b.name(n)?;
        }
        b.statements(&a.body, 0)?;
    }
    Ok((b.extended, b.sequence))
}

fn canonical_float_needed(p: &Program) -> bool {
    fn ty(t: &Type) -> bool {
        match t {
            Type::F32 => true,
            Type::List(x) | Type::Buffer(x) | Type::Option(x) | Type::Vector(x, _) => ty(x),
            Type::Result(a, b) | Type::Map(a, b) | Type::Table(a, b) => ty(a) || ty(b),
            _ => false,
        }
    }
    fn expr(e: &Expr) -> bool {
        let mut found = false;
        crate::analysis::walk(e, |node| {
            found |= matches!(node, Expr::Float(_));
            if let Expr::Let(_, Some(t), _, _) = node {
                found |= ty(t);
            }
        });
        found
    }
    fn statements(ss: &[Statement]) -> bool {
        ss.iter().any(|s| match s {
            Statement::Let(_, t, e) => t.as_ref().is_some_and(ty) || expr(e),
            Statement::If(c, a, b) => expr(c) || statements(a) || statements(b),
            Statement::Return(e) | Statement::Expr(e) | Statement::Emit(_, e) => expr(e),
        })
    }
    p.records.values().any(|fs| fs.iter().any(|(_, t)| ty(t)))
        || p.states
            .iter()
            .chain(&p.keeps)
            .any(|d| ty(&d.ty) || expr(&d.value))
        || p.events.values().any(ty)
        || p.functions
            .iter()
            .any(|f| ty(&f.result) || f.params.iter().any(|(_, t)| ty(t)) || expr(&f.body))
        || p.actions
            .iter()
            .any(|a| ty(&a.result) || a.params.iter().any(|(_, t)| ty(t)) || statements(&a.body))
}
fn control_needed(p: &Program) -> bool {
    fn has(e: &Expr, pure_carriers: bool) -> bool {
        let mut found = false;
        crate::analysis::walk(e, |n| {
            if matches!(n,Expr::Call(name,_) if name=="fold_until"||name=="foldr")
                || (pure_carriers && matches!(n, Expr::String(_) | Expr::Unit))
            {
                found = true;
            }
        });
        found
    }
    fn statements(ss: &[Statement]) -> bool {
        ss.iter().any(|s| match s {
            Statement::If(c, a, b) => has(c, false) || statements(a) || statements(b),
            Statement::Let(_, _, e)
            | Statement::Return(e)
            | Statement::Expr(e)
            | Statement::Emit(_, e) => has(e, false),
        })
    }
    // String/Unit already had fixed action semantics. V6 marks their newly
    // admitted pure-function carriers and the general fold control mechanism.
    p.functions.iter().any(|f| has(&f.body, true))
        || p.states
            .iter()
            .chain(&p.keeps)
            .any(|d| has(&d.value, false))
        || p.actions.iter().any(|a| statements(&a.body))
}
#[cfg(test)]
mod control_domain_tests {
    use super::*;
    #[test]
    fn prepared_construction_retains_the_final_executable_size_bound() {
        // Exercise the production cap without allocating millions of copies
        // of the same projected fields in the test process.
        let p = crate::syntax::parse(
            "module Budget;record R{n:u32,k:u32,}fn f(x:R)->R{return R{..x,n:x.n+1};}",
        ).unwrap();
        let body = &p.functions[0].body;
        let mut bounds = Bounds { remaining: MAX_EXECUTABLE_STRUCTURE, extended: false, sequence: false };
        bounds.function_body(body).unwrap();
        let cost = MAX_EXECUTABLE_STRUCTURE - bounds.remaining;
        assert!(cost > 1);
        for _ in 1..MAX_EXECUTABLE_STRUCTURE / cost {
            bounds.function_body(body).unwrap();
        }
        assert_eq!(bounds.remaining, MAX_EXECUTABLE_STRUCTURE % cost);
        assert_eq!(
            bounds.function_body(body).unwrap_err(),
            "executable core structure size limit exceeded"
        );
    }

    #[test]
    fn report_bounded_body_limits_in_declaration_order() {
        let mut p = crate::syntax::parse(
            "module Demo;fn deep()->u32{return 1;}fn ok()->u32{return 2;}fn long()->u32{return 3;}",
        ).unwrap();
        let deep = (0..=MAX_EXPRESSION_DEPTH)
            .fold(Expr::Num(1), |e, _| Expr::Neg(Box::new(e)));
        p.functions[0].body = deep;
        let first = format!("{NESTING_ERROR} in function deep");
        assert_eq!(validate(&p).unwrap_err(), first);
        p.functions[2].body = (0..=MAX_LEADING_BINDINGS).fold(Expr::Num(1), |e, i| {
            Expr::Let(format!("a{i}"), None, Box::new(Expr::Num(0)), Box::new(e))
        });
        assert_eq!(validate(&p).unwrap_err(), format!("{first}\n{LEADING_ERROR} in function long"));
        for i in 0..MAX_BODY_DIAGNOSTICS {
            let mut f = p.functions[0].clone();
            f.name = format!("another{i}");
            p.functions.push(f);
        }
        let errors = validate(&p).unwrap_err();
        assert_eq!(errors.lines().count(), MAX_BODY_DIAGNOSTICS);
        assert!(errors.starts_with(&first));
        p.functions[1].body = Expr::Double(f64::NAN.to_bits());
        let errors = validate(&p).unwrap_err();
        assert_eq!(errors, format!("{first}\nnon-finite binary64 literal in function ok"));
    }

    #[test]
    fn checked_clones_share_code_until_consumed_for_editing() {
        let checked = CheckedModule::from_source(
            crate::syntax::parse("module Game;query step()->u32{return 3;}").unwrap(),
        )
        .unwrap();
        let ir = crate::action_ir::CheckedActions::elaborate(&checked).unwrap();
        assert!(std::ptr::eq(checked.program(), ir.module().program()));

        let mut edited = checked.into_program();
        edited.actions[0].name = "changed".into();
        assert_eq!(ir.module().program().actions[0].name, "step");
        assert_eq!(ir.execution_actions().unwrap()[0].name, "step");
        let restored =
            crate::action_ir::CheckedActions::from_bytes(ir.module(), &ir.bytes().unwrap()).unwrap();
        assert_eq!(restored.source_identity(), ir.source_identity());
    }

    #[test]
    fn canonical_stream_enforces_inclusive_size_across_buffers() {
        use sha2::{Digest, Sha256};
        let mut code = String::from("module Demo;");
        for i in 0..500 {
            code.push_str(&format!("fn value{i}()->u32{{return {i};}}"));
        }
        let checked = CheckedModule::from_source(crate::syntax::parse(&code).unwrap()).unwrap();
        let bytes = checked.bytes().unwrap();
        assert!(bytes.len() > 32 * 1024);
        let expected = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(canonical_identity(&checked.0, bytes.len()).unwrap(), expected);
        assert_eq!(checked.identity().unwrap(), expected);
        // Reject both a mid-stream overrun and an overrun on the final flush.
        for cap in [0, 17, bytes.len() - 1] {
            assert_eq!(
                canonical_identity(&checked.0, cap).unwrap_err(),
                "core module exceeds byte limit"
            );
        }
    }

    #[test]
    fn identity_tracks_canonical_bytes_across_decode_and_recheck() {
        use sha2::{Digest, Sha256};
        let parse = |x| {
            crate::syntax::parse(&format!("module Demo;fn value()->u32{{return {x};}}")).unwrap()
        };
        let first = CheckedModule::from_source(parse(1)).unwrap();
        let mut bytes = first.bytes().unwrap();
        let expected = format!("{:x}", Sha256::digest(&bytes));
        bytes.push(b'\n');
        let decoded = CheckedModule::from_bytes(&bytes).unwrap();
        assert_eq!(first.identity().unwrap(), expected);
        assert_eq!(decoded.clone().identity().unwrap(), expected);
        let (after, _) = decoded.recheck(parse(2)).unwrap();
        assert_ne!(after.identity().unwrap(), expected);
        assert_eq!(
            after.identity().unwrap(),
            format!("{:x}", Sha256::digest(after.bytes().unwrap()))
        );
        assert_eq!(decoded.identity().unwrap(), expected);
    }

    #[test]
    fn domain_marks_general_pure_control_without_relabelling_unchanged_actions() {
        let action = CheckedModule::from_source(
            crate::syntax::parse("module actions;query unit()->Unit{return ();}").unwrap(),
        )
        .unwrap();
        assert_eq!(action.semantics(), SEMANTICS);
        let pure = CheckedModule::from_source(
            crate::syntax::parse("module pure;fn unit()->Unit{return ();}").unwrap(),
        )
        .unwrap();
        assert_eq!(pure.semantics(), CONTROL_SEMANTICS);
        let fold=CheckedModule::from_source(crate::syntax::parse("module control;fn first(xs:List<u32>)->u32{return fold_until(xs,0,fn(x)=>fn(a)=>x>0,fn(x)=>fn(a)=>x);}").unwrap()).unwrap();
        assert_eq!(fold.semantics(), CONTROL_SEMANTICS);
    }
}
