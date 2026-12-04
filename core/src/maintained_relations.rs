//! Source-bound immutable row projections and indexed word-join observations.
//! Algorithms/proof production and profitable selection remain external.
use crate::{
    action_model::Projection,
    core::{Action, ActionKind, CheckedModule, Expr, Statement, Type},
    definition::{self, CheckedDefinition},
    logic::{Branch, Declaration, Proof, Sort, Term},
    registry, LangResult,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
pub const SEMANTICS: &str = "ink-maintained-relations-v1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Site {
    Keep,
    Query,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub name: String,
    pub site: Site,
    pub roots: Vec<usize>,
    pub tables: Vec<String>,
    pub rows: Vec<Sort>,
    pub row: Vec<Sort>,
    pub state: String,
    pub bindings: Vec<String>,
    pub value: Term,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subjects {
    pub source: String,
    pub objects: BTreeMap<String, registry::Entry>,
    pub subjects: Vec<Subject>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowProjection {
    pub table: String,
    pub project: String,
    pub active: String,
    pub group: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub name: String,
    pub site: Site,
    pub left: usize,
    pub right: usize,
    pub pair: String,
    /// Fixed canonical meanings; supplied declarations must match exactly.
    pub inner_step: String,
    pub inner: String,
    pub outer_step: String,
    pub outer: String,
    pub left_remove: String,
    pub left_replace: String,
    pub right_remove: String,
    pub right_replace: String,
    pub factorisation: Proof,
    pub left_insert: Proof,
    pub left_remove_proof: Proof,
    pub left_replace_proof: Proof,
    pub right_insert: Proof,
    pub right_remove_proof: Proof,
    pub right_replace_proof: Proof,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub schema: u32,
    pub semantics: String,
    pub input_core_sha256: String,
    pub knowledge: registry::Bundle,
    pub projections: Vec<RowProjection>,
    pub joins: Vec<Join>,
}
#[derive(Clone, Debug)]
pub struct CheckedRelations {
    module: CheckedModule,
    package: Package,
    definition: CheckedDefinition,
    subjects: Vec<Subject>,
    payloads: Vec<Sort>,
}
impl CheckedRelations {
    pub fn module(&self) -> &CheckedModule {
        &self.module
    }
    pub fn package(&self) -> &Package {
        &self.package
    }
    pub fn definition(&self) -> &CheckedDefinition {
        &self.definition
    }
    pub fn subjects(&self) -> &[Subject] {
        &self.subjects
    }
    pub fn payloads(&self) -> &[Sort] {
        &self.payloads
    }
    pub fn require_module(&self, module: &CheckedModule) -> LangResult<()> {
        if module.bytes()? != self.module.bytes()? {
            return Err("relational source mismatch".into());
        }
        Ok(())
    }
}
fn v(n: &str) -> Term {
    Term::Var(n.into())
}
fn c(f: &str, args: Vec<Term>) -> Term {
    Term::Call {
        function: f.into(),
        arguments: args,
    }
}
fn b(op: &str, a: Term, z: Term) -> Term {
    Term::Binary {
        op: op.into(),
        left: Box::new(a),
        right: Box::new(z),
    }
}
fn choose(condition: Term, on_true: Term, on_false: Term) -> Term {
    Term::If {
        condition: Box::new(condition),
        on_true: Box::new(on_true),
        on_false: Box::new(on_false),
    }
}
fn ctor(sort: &Sort, tag: usize, args: Vec<Term>) -> Term {
    let Sort::Data(datatype) = sort else {
        unreachable!()
    };
    Term::Construct {
        datatype: datatype.clone(),
        constructor: tag,
        arguments: args,
    }
}
fn function(
    params: Vec<(&str, Sort)>,
    result: Sort,
    body: Term,
    recursive: Option<usize>,
) -> Declaration {
    Declaration::Function {
        params: params.into_iter().map(|(n, t)| (n.into(), t)).collect(),
        result,
        body,
        recursive,
    }
}
fn rows_match(value: Term, empty: Term, node: Term) -> Term {
    Term::Match {
        scrutinee: Box::new(value),
        branches: vec![
            Branch {
                bindings: vec![],
                body: empty,
            },
            Branch {
                bindings: vec!["key".into(), "row".into(), "tail".into()],
                body: node,
            },
        ],
    }
}
fn flat_source(ty: &Type, p: &crate::core::Program) -> bool {
    match ty {
        Type::U64 | Type::U32 | Type::I32 | Type::Bool | Type::Unit => true,
        Type::Named(n) => p.records.get(n).is_some_and(|fields| {
            !fields.is_empty()
                && fields.len() <= 16
                && fields.iter().all(|(_, t)| {
                    matches!(
                        t,
                        Type::U64 | Type::U32 | Type::I32 | Type::Bool | Type::Unit
                    )
                })
        }),
        _ => false,
    }
}
fn source_domain(module: &CheckedModule) -> LangResult<()> {
    let p = module.program();
    if !p.contracts.is_empty() {
        return Err(
            "relational projections exclude contracts, learning, tasks and protocols".into(),
        );
    }
    if module.bytes()?.len() > 4_000_000 {
        return Err("relational source byte budget".into());
    }
    // Bound endpoint/type analysis before synthesizing queries or deriving
    // projections; optional exhaustion must retain ordinary source execution.
    if p.states.len() > 16 || p.keeps.len().saturating_add(p.actions.len()) > 128 {
        return Err("relational endpoint/root budget".into());
    }
    let mut work = 0usize;
    for keep in &p.keeps {
        if crate::local_collections::owned(&keep.ty, p) {
            return Err("relational projections exclude affine keeps".into());
        }
        work += crate::analysis::node_count(&keep.value, 8192usize.saturating_sub(work))
            .ok_or("relational source work budget")?;
    }
    for f in &p.functions {
        if f.params
            .iter()
            .any(|(_, t)| crate::local_collections::owned(t, p))
            || crate::local_collections::owned(&f.result, p)
        {
            return Err("relational projections exclude affine helpers".into());
        }
        work += crate::analysis::node_count(&f.body, 8192usize.saturating_sub(work))
            .ok_or("relational source work budget")?;
        let mut owned = false;
        crate::analysis::typed_walk_context(p, f, |node, env, context| {
            if matches!(node, Expr::Call(..) | Expr::Method(..) | Expr::Let(..)) {
                if let Ok(ty) = crate::check::infer_context(node, env, p, context) {
                    owned |= crate::local_collections::owned(&ty, p);
                }
            }
        })?;
        if owned {
            return Err("relational projections exclude affine helper work".into());
        }
    }
    Ok(())
}
/// Actual source endpoints and effects, not producer-supplied descriptions.
pub fn subjects(module: &CheckedModule) -> LangResult<Subjects> {
    source_domain(module)?;
    let p = module.program();
    let mut expanded = p.clone();
    let mut keep_names = vec![];
    for (i, k) in p.keeps.iter().enumerate() {
        let mut name = format!("__ink_relation_{i}");
        while expanded.actions.iter().any(|a| a.name == name)
            || expanded.functions.iter().any(|f| f.name == name)
        {
            name.push('_');
        }
        expanded.actions.push(Action {
            name: name.clone(),
            kind: ActionKind::Query,
            params: vec![],
            result: k.ty.clone(),
            reads: vec![k.name.clone()],
            writes: vec![],
            emits: vec![],
            body: vec![Statement::Return(Expr::Var(k.name.clone()))],
        });
        keep_names.push(name);
    }
    let checked = CheckedModule::from_source(expanded)?;
    let model = Projection::derive(&checked)?;
    let actions = crate::action_ir::CheckedActions::elaborate_with_frozen_roots(module)?;
    let effects = crate::effects::CheckedEffects::derive(&actions)?;
    let mut out = vec![];
    let mut endpoints = vec![];
    for (i, k) in p.keeps.iter().enumerate() {
        if k.ty == Type::U64 {
            if let Some(e) = effects.keep(&k.name) {
                endpoints.push((
                    k.name.clone(),
                    keep_names[i].clone(),
                    Site::Keep,
                    e.access.reads.clone(),
                ));
            }
        }
    }
    for a in &p.actions {
        if a.kind == ActionKind::Query
            && a.params.is_empty()
            && a.result == Type::U64
            && a.writes.is_empty()
            && a.emits.is_empty()
        {
            if let Some(e) = effects.action(&a.name) {
                endpoints.push((
                    a.name.clone(),
                    a.name.clone(),
                    Site::Query,
                    e.access.reads.clone(),
                ));
            }
        }
    }
    for (name, entry, site, reads) in endpoints {
        let roots = p
            .states
            .iter()
            .enumerate()
            .filter(|(_, s)| reads.contains(&s.name))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if roots.len() != 2 {
            continue;
        }
        if roots.iter().any(|i|!matches!(&p.states[*i].ty,Type::Table(key,row)if **key==Type::U64&&flat_source(row,p))){continue;}
        let Some(action) = model.actions.get(&entry) else {
            continue;
        };
        let Term::Construct {
            constructor: 0,
            arguments,
            ..
        } = &action.case.normal
        else {
            continue;
        };
        let mut rows = vec![];
        let mut row = vec![];
        for i in &roots {
            let t = &model.tables[*i];
            rows.push(Sort::Data(t.datatype.clone()));
            let Declaration::Datatype { constructors } = serde_json::from_value::<Declaration>(
                model.objects[&t.datatype].payload["declaration"].clone(),
            )
            .map_err(|e| e.to_string())?
            else {
                return Err("relational table carrier".into());
            };
            row.push(constructors[1].fields[1].clone());
        }
        out.push(Subject {
            name,
            site,
            tables: roots.iter().map(|i| p.states[*i].name.clone()).collect(),
            roots,
            rows,
            row,
            state: model.state.clone(),
            bindings: action.case.bindings.clone(),
            value: arguments[0].clone(),
        });
    }
    Ok(Subjects {
        source: module.identity()?,
        objects: model.objects,
        subjects: out,
    })
}
fn declaration(objects: &BTreeMap<String, registry::Entry>, id: &str) -> LangResult<Declaration> {
    serde_json::from_value(
        objects
            .get(id)
            .ok_or("relational definition missing")?
            .payload["declaration"]
            .clone(),
    )
    .map_err(|e| e.to_string())
}
fn signature(
    objects: &BTreeMap<String, registry::Entry>,
    id: &str,
    want: &[Sort],
    result: &Sort,
) -> LangResult<()> {
    if !matches!(declaration(objects,id)?,Declaration::Function{params,result:r,..}if params.iter().map(|(_,t)|t.clone()).collect::<Vec<_>>()==want&&&r==result)
    {
        return Err("relational function signature".into());
    }
    Ok(())
}
fn payload(objects: &BTreeMap<String, registry::Entry>, id: &str) -> LangResult<Sort> {
    let Declaration::Function {
        result: Sort::Data(name),
        ..
    } = declaration(objects, id)?
    else {
        return Err("relational projection must return a scalar record".into());
    };
    if !matches!(declaration(objects,&name)?,Declaration::Datatype{constructors}if constructors.len()==1&&!constructors[0].fields.is_empty()&&constructors[0].fields.len()<=16&&constructors[0].fields.iter().all(|t|matches!(t,Sort::U64|Sort::Bool)))
    {
        return Err("relational projection record carrier".into());
    }
    Ok(Sort::Data(name))
}
/// Expected executable declarations defining the index observation literally.
/// Algorithms cannot authenticate their own meaning by naming a helper.
fn meanings(
    s: &Subject,
    j: &Join,
    ps: &[RowProjection],
    payloads: &[Sort],
) -> Vec<(String, Declaration)> {
    let l = &ps[j.left];
    let r = &ps[j.right];
    let lp = payloads[j.left].clone();
    let rp = payloads[j.right].clone();
    let key_equal = b(
        "==",
        c(&l.group, vec![v("left_key"), v("left")]),
        c(&r.group, vec![v("right_key"), v("right")]),
    );
    let inner_condition = b(
        "&&",
        c(&r.active, vec![v("right_key"), v("right")]),
        key_equal,
    );
    let inner_step = function(
        vec![
            ("left_key", Sort::U64),
            ("left", lp.clone()),
            ("right_key", Sort::U64),
            ("right", rp.clone()),
        ],
        Sort::U64,
        choose(
            inner_condition,
            c(
                &j.pair,
                vec![v("left_key"), v("left"), v("right_key"), v("right")],
            ),
            Term::U64(0),
        ),
        None,
    );
    let inner = function(
        vec![
            ("rows", s.rows[1].clone()),
            ("left_key", Sort::U64),
            ("left", lp.clone()),
        ],
        Sort::U64,
        rows_match(
            v("rows"),
            Term::U64(0),
            b(
                "+",
                c(
                    &j.inner_step,
                    vec![
                        v("left_key"),
                        v("left"),
                        v("key"),
                        c(&r.project, vec![v("key"), v("row")]),
                    ],
                ),
                Term::SelfCall(vec![v("tail"), v("left_key"), v("left")]),
            ),
        ),
        Some(0),
    );
    let outer_step = function(
        vec![
            ("left_key", Sort::U64),
            ("left", lp.clone()),
            ("right", s.rows[1].clone()),
        ],
        Sort::U64,
        choose(
            c(&l.active, vec![v("left_key"), v("left")]),
            c(&j.inner, vec![v("right"), v("left_key"), v("left")]),
            Term::U64(0),
        ),
        None,
    );
    let outer = function(
        vec![("rows", s.rows[0].clone()), ("right", s.rows[1].clone())],
        Sort::U64,
        rows_match(
            v("rows"),
            Term::U64(0),
            b(
                "+",
                c(
                    &j.outer_step,
                    vec![
                        v("key"),
                        c(&l.project, vec![v("key"), v("row")]),
                        v("right"),
                    ],
                ),
                Term::SelfCall(vec![v("tail"), v("right")]),
            ),
        ),
        Some(0),
    );
    let mut out = vec![
        (j.inner_step.clone(), inner_step),
        (j.inner.clone(), inner),
        (j.outer_step.clone(), outer_step),
        (j.outer.clone(), outer),
    ];
    for side in 0..2 {
        for replace in [false, true] {
            let rows = s.rows[side].clone();
            let other = s.rows[1 - side].clone();
            let nil = ctor(&rows, 0, vec![]);
            let point = |value: Term| {
                let one = ctor(&rows, 1, vec![v("key"), value, nil.clone()]);
                if side == 0 {
                    c(&j.outer, vec![one, v("other")])
                } else {
                    c(&j.outer, vec![v("other"), one])
                }
            };
            let difference = b(
                "-",
                if replace {
                    point(v("new"))
                } else {
                    Term::U64(0)
                },
                point(v("row")),
            );
            let mut recurse = vec![v("tail"), v("target")];
            if replace {
                recurse.push(v("new"));
            }
            recurse.push(v("other"));
            let mut params = vec![("rows", rows), ("target", Sort::U64)];
            if replace {
                params.push(("new", s.row[side].clone()));
            }
            params.push(("other", other));
            let decl = function(
                params,
                Sort::U64,
                rows_match(
                    v("rows"),
                    Term::U64(0),
                    b(
                        "+",
                        choose(b("==", v("target"), v("key")), difference, Term::U64(0)),
                        Term::SelfCall(recurse),
                    ),
                ),
                Some(0),
            );
            let id = match (side, replace) {
                (0, false) => &j.left_remove,
                (0, true) => &j.left_replace,
                (1, false) => &j.right_remove,
                _ => &j.right_replace,
            };
            out.push((id.clone(), decl));
        }
    }
    out
}
fn references(decl: &Declaration) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Declaration::Function {
        params,
        result,
        body,
        ..
    } = decl
    {
        for sort in params.iter().map(|(_, t)| t).chain(std::iter::once(result)) {
            if let Sort::Data(id) = sort {
                out.insert(id.clone());
            }
        }
        crate::logic::walk_term(body, |t| match t {
            Term::Call { function, .. } => {
                out.insert(function.clone());
            }
            Term::Construct { datatype, .. } => {
                out.insert(datatype.clone());
            }
            _ => (),
        });
    }
    out
}
pub fn from_bytes(bytes: &[u8]) -> LangResult<Package> {
    crate::bounded_json::decode(bytes)
}
pub fn check(module: &CheckedModule, package: &Package) -> LangResult<CheckedRelations> {
    source_domain(module)?;
    if package.schema != 1
        || package.semantics != SEMANTICS
        || package.input_core_sha256 != module.identity()?
        || package.projections.is_empty()
        || package.projections.len() > 16
        || package.joins.is_empty()
        || package.joins.len() > 8
    {
        return Err("relational package binding/count".into());
    }
    let source = subjects(module)?;
    for (id, object) in &source.objects {
        if package
            .knowledge
            .objects
            .get(id)
            .is_none_or(|o| registry::canonical(o).ok() != registry::canonical(object).ok())
        {
            return Err("relational source definitions missing or changed".into());
        }
    }
    let p = module.program();
    let mut payloads = vec![];
    let mut exports = BTreeSet::new();
    let mut used = BTreeSet::new();
    let model = Projection::derive(module)?;
    for node in &package.projections {
        let index = p
            .states
            .iter()
            .position(|s| s.name == node.table)
            .ok_or("relational projection root")?;
        let Type::Table(key, row) = &p.states[index].ty else {
            return Err("relational projection table".into());
        };
        if **key != Type::U64 || !flat_source(row, p) {
            return Err("relational projection source row capability".into());
        }
        let table = &model.tables[index];
        let Declaration::Datatype { constructors } = declaration(&source.objects, &table.datatype)?
        else {
            return Err("relational source row".into());
        };
        let row_sort = constructors[1].fields[1].clone();
        let sort = payload(&package.knowledge.objects, &node.project)?;
        signature(
            &package.knowledge.objects,
            &node.project,
            &[Sort::U64, row_sort],
            &sort,
        )?;
        signature(
            &package.knowledge.objects,
            &node.active,
            &[Sort::U64, sort.clone()],
            &Sort::Bool,
        )?;
        signature(
            &package.knowledge.objects,
            &node.group,
            &[Sort::U64, sort.clone()],
            &Sort::U64,
        )?;
        exports.extend([
            node.project.clone(),
            node.active.clone(),
            node.group.clone(),
        ]);
        payloads.push(sort);
    }
    let mut selected = vec![];
    let mut sites = BTreeSet::new();
    for j in &package.joins {
        if j.left >= package.projections.len()
            || j.right >= package.projections.len()
            || j.left == j.right
        {
            return Err("relational projection edge".into());
        }
        let left = &package.projections[j.left];
        let right = &package.projections[j.right];
        if left.table == right.table {
            return Err("relational self joins require separate support".into());
        }
        let s = source
            .subjects
            .iter()
            .find(|s| {
                s.name == j.name
                    && s.site == j.site
                    && s.tables == vec![left.table.clone(), right.table.clone()]
            })
            .ok_or("relational source observation capability")?
            .clone();
        if !sites.insert((j.name.clone(), format!("{:?}", j.site))) {
            return Err("duplicate relational source observation".into());
        }
        used.extend([j.left, j.right]);
        signature(
            &package.knowledge.objects,
            &j.pair,
            &[
                Sort::U64,
                payloads[j.left].clone(),
                Sort::U64,
                payloads[j.right].clone(),
            ],
            &Sort::U64,
        )?;
        exports.insert(j.pair.clone());
        for (id, decl) in meanings(&s, j, &package.projections, &payloads) {
            let expected =
                registry::Entry::from_declaration(&decl, references(&decl).into_iter().collect())?;
            if registry::identity(&expected)? != id
                || package.knowledge.objects.get(&id).is_none_or(|entry| {
                    registry::canonical(entry).ok() != registry::canonical(&expected).ok()
                })
            {
                return Err("relational fixed meaning missing or changed".into());
            }
        }
        selected.push(s);
    }
    if used.len() != package.projections.len() {
        return Err("unused relational projection".into());
    }
    let (definition, context) = definition::check_registry_with_context(
        &package.knowledge,
        &exports.into_iter().collect::<Vec<_>>(),
    )?;
    for (s, j) in selected.iter().zip(&package.joins) {
        let Declaration::Datatype { constructors } = declaration(&source.objects, &s.state)? else {
            return Err("relational state carrier".into());
        };
        let fields = &constructors[0].fields;
        if fields.len() != s.bindings.len() {
            return Err("relational state bindings".into());
        }
        let params = s
            .bindings
            .iter()
            .cloned()
            .zip(fields.iter().cloned())
            .collect::<Vec<_>>();
        context
            .check(
                &params,
                &[],
                &s.value,
                &c(
                    &j.outer,
                    vec![v(&s.bindings[s.roots[0]]), v(&s.bindings[s.roots[1]])],
                ),
                &j.factorisation,
            )
            .map_err(|e| format!("{}/factorisation: {e}", j.name))?;
        for side in 0..2 {
            for (name, proof) in if side == 0 {
                vec![
                    ("insert", &j.left_insert),
                    ("remove", &j.left_remove_proof),
                    ("replace", &j.left_replace_proof),
                ]
            } else {
                vec![
                    ("insert", &j.right_insert),
                    ("remove", &j.right_remove_proof),
                    ("replace", &j.right_replace_proof),
                ]
            } {
                let table = &model.tables[s.roots[side]];
                let op = match name {
                    "insert" => &table.insert,
                    "remove" => &table.remove,
                    _ => &table.replace,
                };
                let mut params = vec![
                    ("rows".into(), s.rows[side].clone()),
                    ("target".into(), Sort::U64),
                ];
                if name != "remove" {
                    params.push(("new".into(), s.row[side].clone()));
                }
                params.push(("other".into(), s.rows[1 - side].clone()));
                let mut args = vec![v("rows"), v("target")];
                if name != "remove" {
                    args.push(v("new"));
                }
                let changed = c(op, args.clone());
                let query = |rows| {
                    if side == 0 {
                        c(&j.outer, vec![rows, v("other")])
                    } else {
                        c(&j.outer, vec![v("other"), rows])
                    }
                };
                let delta = if name == "insert" {
                    query(ctor(
                        &s.rows[side],
                        1,
                        vec![v("target"), v("new"), ctor(&s.rows[side], 0, vec![])],
                    ))
                } else {
                    args.push(v("other"));
                    c(
                        match (side, name) {
                            (0, "remove") => &j.left_remove,
                            (0, _) => &j.left_replace,
                            (1, "remove") => &j.right_remove,
                            _ => &j.right_replace,
                        },
                        args,
                    )
                };
                context
                    .check(
                        &params,
                        &[],
                        &query(changed),
                        &b("+", query(v("rows")), delta),
                        proof,
                    )
                    .map_err(|e| {
                        format!(
                            "{}/{} {name}: {e}",
                            j.name,
                            if side == 0 { "left" } else { "right" }
                        )
                    })?;
            }
        }
    }
    Ok(CheckedRelations {
        module: module.clone(),
        package: package.clone(),
        definition,
        subjects: selected,
        payloads,
    })
}
