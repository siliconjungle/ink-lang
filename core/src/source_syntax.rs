//! Lossless reification of the complete checked module and resolved actions.
//! This binds code data, not the meaning of an interpreter or a replacement.
use crate::{
    action_ir::CheckedActions,
    logic::{Constructor, Context, Declaration, Sort, Term},
    registry::{Bundle, CheckedBundle},
    LangResult,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub const SEMANTICS: &str = "ink-source-syntax-v1";
const MAX_TERMS: usize = 100_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roles {
    pub schema: u32,
    pub semantics: String,
    pub words: String,
    pub fields: String,
    pub node: String,
    pub nodes: String,
    pub image: String,
    pub program: String,
}
fn ctor(id: &str, constructor: usize, arguments: Vec<Term>) -> Term {
    Term::Construct {
        datatype: id.into(),
        constructor,
        arguments,
    }
}
fn datatype(constructors: Vec<(&str, Vec<Sort>)>) -> Declaration {
    Declaration::Datatype {
        constructors: constructors
            .into_iter()
            .map(|(name, fields)| Constructor {
                name: name.into(),
                fields,
            })
            .collect(),
    }
}
/// General syntax grammar, independent of a program's algorithms and layouts.
/// Arrays and fields refer to a flat postorder node table. Trees preserve order
/// with logarithmic nesting; cached left counts are computed, never supplied.
pub fn grammar(r: &Roles) -> Vec<(String, Declaration)> {
    let data = |id: &str| Sort::Data(id.into());
    vec![
        (
            r.words.clone(),
            datatype(vec![
                ("Empty", vec![]),
                ("Word", vec![Sort::U64]),
                ("Branch", vec![Sort::U64, Sort::SelfType, Sort::SelfType]),
            ]),
        ),
        (
            r.fields.clone(),
            datatype(vec![
                ("Empty", vec![]),
                ("Field", vec![Sort::U64, Sort::U64]),
                ("Branch", vec![Sort::U64, Sort::SelfType, Sort::SelfType]),
            ]),
        ),
        (
            r.node.clone(),
            datatype(vec![
                ("Null", vec![]),
                ("Bool", vec![Sort::Bool]),
                ("Number", vec![Sort::U64]),
                ("Text", vec![Sort::U64, data(&r.words)]),
                ("Array", vec![data(&r.words)]),
                ("Object", vec![data(&r.fields)]),
            ]),
        ),
        (
            r.nodes.clone(),
            datatype(vec![
                ("Empty", vec![]),
                ("Node", vec![data(&r.node)]),
                ("Branch", vec![Sort::U64, Sort::SelfType, Sort::SelfType]),
            ]),
        ),
        (
            r.image.clone(),
            datatype(vec![("Image", vec![data(&r.nodes), Sort::U64])]),
        ),
    ]
}
struct Encoder<'a> {
    roles: &'a Roles,
    nodes: Vec<Term>,
    left: usize,
    max_depth: usize,
}
impl Encoder<'_> {
    fn construct(&mut self, id: &str, tag: usize, args: Vec<Term>) -> LangResult<Term> {
        // Charge primitive argument terms as well as every constructor.
        let charge = 1 + args
            .iter()
            .filter(|t| matches!(t, Term::U64(_) | Term::Bool(_)))
            .count();
        self.left = self
            .left
            .checked_sub(charge)
            .ok_or("source syntax term budget exhausted")?;
        Ok(ctor(id, tag, args))
    }
    fn tree(&mut self, id: &str, leaves: &[Term]) -> LangResult<Term> {
        match leaves.len() {
            0 => self.construct(id, 0, vec![]),
            1 => Ok(leaves[0].clone()),
            n => {
                let half = n / 2;
                let a = self.tree(id, &leaves[..half])?;
                let b = self.tree(id, &leaves[half..])?;
                self.construct(id, 2, vec![Term::U64(half as u64), a, b])
            }
        }
    }
    fn words(&mut self, words: &[u64]) -> LangResult<Term> {
        let id = self.roles.words.clone();
        let leaves = words
            .iter()
            .map(|&n| self.construct(&id, 1, vec![Term::U64(n)]))
            .collect::<LangResult<Vec<_>>>()?;
        self.tree(&id, &leaves)
    }
    // Emit children before their container, retaining sorted key/value order.
    // The JSON can be hundreds of containers deep even for a checked body.
    // Keep pending work off the native stack and bounded by the term budget.
    fn node(&mut self, root: &Value) -> LangResult<u64> {
        enum Work<'a> {
            Visit(&'a Value, usize),
            Text(&'a str),
            Array(usize),
            Object(usize),
        }
        let id = self.roles.node.clone();
        let fields = self.roles.fields.clone();
        let mut pending = vec![Work::Visit(root, 0)];
        let mut refs = Vec::new();
        while let Some(work) = pending.pop() {
            let node = match work {
                Work::Visit(_, depth) if depth > self.max_depth => {
                    return Err("source syntax JSON depth limit".into());
                }
                Work::Visit(Value::Null, _) => self.construct(&id, 0, vec![])?,
                Work::Visit(Value::Bool(v), _) => self.construct(&id, 1, vec![Term::Bool(*v)])?,
                Work::Visit(Value::Number(n), _) => {
                    let n = n.as_u64().ok_or("source syntax requires unsigned integer JSON")?;
                    self.construct(&id, 2, vec![Term::U64(n)])?
                }
                Work::Visit(Value::String(text), _) => {
                    pending.push(Work::Text(text));
                    continue;
                }
                Work::Text(text) => {
                    let words = text.as_bytes().chunks(8).map(|chunk| {
                        let mut word = [0; 8];
                        word[..chunk.len()].copy_from_slice(chunk);
                        u64::from_le_bytes(word)
                    }).collect::<Vec<_>>();
                    let words = self.words(&words)?;
                    self.construct(&id, 3, vec![Term::U64(text.len() as u64), words])?
                }
                Work::Visit(Value::Array(xs), depth) => {
                    if xs.len() >= self.left.saturating_sub(pending.len()) {
                        return Err("source syntax term budget exhausted".into());
                    }
                    pending.push(Work::Array(refs.len()));
                    pending.extend(xs.iter().rev().map(|x| Work::Visit(x, depth + 1)));
                    continue;
                }
                Work::Visit(Value::Object(xs), depth) => {
                    if xs.len().saturating_mul(2) >= self.left.saturating_sub(pending.len()) {
                        return Err("source syntax term budget exhausted".into());
                    }
                    pending.push(Work::Object(refs.len()));
                    let mut sorted = xs.iter().collect::<Vec<_>>();
                    sorted.sort_by(|a, b| a.0.cmp(b.0));
                    for (key, value) in sorted.into_iter().rev() {
                        pending.push(Work::Visit(value, depth + 1));
                        pending.push(Work::Text(key));
                    }
                    continue;
                }
                Work::Array(start) => {
                    let words = self.words(&refs[start..])?;
                    refs.truncate(start);
                    self.construct(&id, 4, vec![words])?
                }
                Work::Object(start) => {
                    let mut leaves = vec![];
                    for pair in refs[start..].chunks_exact(2) {
                        leaves.push(self.construct(
                            &fields, 1, vec![Term::U64(pair[0]), Term::U64(pair[1])],
                        )?);
                    }
                    refs.truncate(start);
                    let tree = self.tree(&fields, &leaves)?;
                    self.construct(&id, 5, vec![tree])?
                }
            };
            refs.push(self.nodes.len() as u64);
            self.nodes.push(node);
        }
        refs.pop().ok_or_else(|| "empty source syntax image".into())
    }
}
fn roles(r: &Roles) -> LangResult<()> {
    if r.schema != 1 || r.semantics != SEMANTICS {
        return Err("incompatible source syntax model".into());
    }
    let ids = [&r.words, &r.fields, &r.node, &r.nodes, &r.image, &r.program];
    for id in ids {
        crate::content::identity(id)?;
    }
    let unique = ids.into_iter().collect::<std::collections::BTreeSet<_>>();
    if unique.len() != ids.len() {
        return Err("source syntax roles must be distinct".into());
    }
    Ok(())
}
/// Expected literal definition; no producer controls the source or typed tree.
pub fn definition(actions: &CheckedActions, r: &Roles) -> LangResult<Declaration> {
    roles(r)?;
    let module = actions.module().json()?;
    let actions: Value = crate::bounded_json::decode_source(&actions.bytes()?)?;
    let mut value = serde_json::json!({"schema":1,"semantics":SEMANTICS});
    value["module"] = module;
    value["typed_actions"] = actions;
    let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    if bytes.len() > crate::core::MAX_BYTES * 2 {
        return Err("source syntax image byte limit".into());
    }
    // The outer image adds one level to the two independently bounded
    // components. Keep the term count and kernel depth checks unchanged.
    let body = encode_image(&value, r, crate::nesting::limit(crate::bounded_json::SOURCE_DEPTH) + 1)?;
    Ok(Declaration::Function {
        params: vec![],
        result: Sort::Data(r.image.clone()),
        body,
        recursive: None,
    })
}
fn encode_image(value: &Value, r: &Roles, max_depth: usize) -> LangResult<Term> {
    let mut encoder = Encoder {
        roles: r,
        max_depth,
        nodes: vec![],
        left: MAX_TERMS,
    };
    let root = encoder.node(value)?;
    let nodes = std::mem::take(&mut encoder.nodes);
    let leaves = nodes
        .into_iter()
        .map(|n| encoder.construct(&r.nodes, 1, vec![n]))
        .collect::<LangResult<Vec<_>>>()?;
    let table = encoder.tree(&r.nodes, &leaves)?;
    encoder.construct(&r.image, 0, vec![table, Term::U64(root)])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn roles() -> Roles {
        Roles {
            schema: 1,
            semantics: SEMANTICS.into(),
            words: format!("{:064x}", 1),
            fields: format!("{:064x}", 2),
            node: format!("{:064x}", 3),
            nodes: format!("{:064x}", 4),
            image: format!("{:064x}", 5),
            program: format!("{:064x}", 6),
        }
    }
    fn parts(t: &Term) -> (usize, &[Term]) {
        if let Term::Construct {
            constructor,
            arguments,
            ..
        } = t
        {
            (*constructor, arguments)
        } else {
            panic!("constructor expected")
        }
    }
    fn number(t: &Term) -> u64 {
        if let Term::U64(n) = t {
            *n
        } else {
            panic!("number expected")
        }
    }
    fn leaves(t: &Term) -> Vec<&[Term]> {
        let (tag, args) = parts(t);
        match tag {
            0 => {
                assert!(args.is_empty());
                vec![]
            }
            1 => vec![args],
            2 => {
                let mut left = leaves(&args[1]);
                assert_eq!(number(&args[0]) as usize, left.len());
                left.extend(leaves(&args[2]));
                left
            }
            _ => panic!("tree tag"),
        }
    }
    // Independent decoder also validates that references always point backwards.
    fn decode(t: &Term) -> Value {
        let (_, image) = parts(t);
        let mut values = Vec::<Value>::new();
        for leaf in leaves(&image[0]) {
            let (tag, args) = parts(&leaf[0]);
            let value = match tag {
                0 => Value::Null,
                1 => {
                    if let Term::Bool(b) = args[0] {
                        Value::Bool(b)
                    } else {
                        panic!("bool")
                    }
                }
                2 => Value::from(number(&args[0])),
                3 => {
                    let bytes = leaves(&args[1])
                        .iter()
                        .flat_map(|x| number(&x[0]).to_le_bytes())
                        .collect::<Vec<_>>();
                    let len = number(&args[0]) as usize;
                    assert!(len <= bytes.len());
                    assert!(bytes[len..].iter().all(|&b| b == 0));
                    Value::String(String::from_utf8(bytes[..len].to_vec()).unwrap())
                }
                4 => Value::Array(
                    leaves(&args[0])
                        .iter()
                        .map(|a| values[number(&a[0]) as usize].clone())
                        .collect(),
                ),
                5 => {
                    let mut object = serde_json::Map::new();
                    for field in leaves(&args[0]) {
                        let key = values[number(&field[0]) as usize]
                            .as_str()
                            .unwrap()
                            .to_owned();
                        assert!(object
                            .insert(key, values[number(&field[1]) as usize].clone())
                            .is_none());
                    }
                    Value::Object(object)
                }
                _ => panic!("JSON tag"),
            };
            values.push(value);
        }
        values[number(&image[1]) as usize].clone()
    }
    #[test]
    fn lossless_unicode_words_order_and_balancing_boundaries() {
        let roles = roles();
        for n in [0, 1, 2, 3, 7, 8, 9, 63, 64, 65, 255, 256, 257] {
            let value = serde_json::json!({"text":"\u{0}🙂é\r\n", "maximum":u64::MAX,
                "empty":{}, "booleans":[true,false,null], "ordered":(0..n).collect::<Vec<u64>>()});
            let term = encode_image(&value, &roles, 128).unwrap();
            assert_eq!(decode(&term), value);
            // The immutable database's existing depth bound must accept the encoding.
            crate::registry::canonical(&term).unwrap();
        }
    }
    #[test]
    fn full_module_and_typed_actions_roundtrip_through_unchanged_kernel() {
        let roles = roles();
        for source in [
            "module demo; record Row { value:u32, } state Rows:Table<u32,Row> = Table.empty(); fn twice(x:u64)->u64 {return x+x;} query read()->Option<Row> reads(Rows) {return Rows.get(1);}"
            , "module numeric; fn negate(x:f32)->f32{return -x;} fn initial()->f32{return 1.5;} fn mapped(xs:List<i32>)->List<i32>{return repeat(3,xs,fn(i)=>fn(acc)=>acc.map(fn(x)=>x+1));}"
            , "module recursive_types; record Chain { value:u64, next:Option<Chain>, } fn next(x:Chain)->Option<Chain>{return x.next;}"
        ] {
        let module = crate::core::CheckedModule::from_source(crate::syntax::parse(source).unwrap()).unwrap();
        let actions = CheckedActions::elaborate_with_frozen_roots(&module).unwrap();
        let declaration = definition(&actions, &roles).unwrap();
        let mut context = Context::default();
        for (id, d) in grammar(&roles) {
            context.declare(id, &d).unwrap();
        }
        context
            .declare(roles.program.clone(), &declaration)
            .unwrap();
        let actual = context
            .evaluate(
                &[],
                &Term::Call {
                    function: roles.program.clone(),
                    arguments: vec![],
                },
            )
            .unwrap();
        let expected = serde_json::json!({"schema":1,"semantics":SEMANTICS,
            "module":serde_json::from_slice::<Value>(&module.bytes().unwrap()).unwrap(),
            "typed_actions":serde_json::from_slice::<Value>(&actions.bytes().unwrap()).unwrap()});
        assert_eq!(decode(&actual), expected);
        }
    }
    #[test]
    fn bounded_invalid_values_fail_without_relaxing_kernel_limits() {
        let roles = roles();
        for invalid in [serde_json::json!(-1), serde_json::json!(1.5)] {
            assert!(encode_image(&invalid, &roles, 128).is_err());
        }
        let wide = Value::Array(vec![Value::Null; 30_000]);
        assert!(encode_image(&wide, &roles, 128).unwrap_err().contains("budget"));
        let mut deep = Value::Null;
        for _ in 0..130 {
            deep = Value::Array(vec![deep]);
        }
        assert!(encode_image(&deep, &roles, 128).unwrap_err().contains("depth"));
    }
}
/// Private witness authenticates complete code data. It does not bind an
/// interpreter, install a replacement or certify a generated representation.
pub struct BoundSyntax {
    source: String,
    actions: String,
    roles: Roles,
    context: Context,
}
impl BoundSyntax {
    pub fn bind(actions: &CheckedActions, bundle: &Bundle, r: &Roles) -> LangResult<Self> {
        roles(r)?;
        if !bundle.roots.contains(&r.program) {
            return Err("source syntax program is not a public root".into());
        }
        let context = CheckedBundle::check(bundle)?.first_order_context()?;
        for (id, declaration) in grammar(r) {
            context.matches_definition(&id, &declaration)?;
        }
        context.matches_definition(&r.program, &definition(actions, r)?)?;
        Ok(Self {
            source: actions.source_identity().into(),
            actions: actions.identity()?,
            roles: r.clone(),
            context,
        })
    }
    pub fn source_identity(&self) -> &str {
        &self.source
    }
    pub fn actions_identity(&self) -> &str {
        &self.actions
    }
    pub fn roles(&self) -> &Roles {
        &self.roles
    }
    pub fn context(&self) -> &Context {
        &self.context
    }
    pub fn program_call(&self) -> Term {
        Term::Call {
            function: self.roles.program.clone(),
            arguments: vec![],
        }
    }
}
