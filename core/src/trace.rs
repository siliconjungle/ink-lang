//! Bounded observations of trusted reference execution. Nothing here invokes
//! an observer callback, rewrites code, chooses a branch or supplies a value.
//! Each recording owns its static site index and is dropped on unwind.
use super::{Exec, Failure, Runtime, Value as State};
use crate::{
    action_ir::{Body, Instruction, Node},
    core::{CheckedModule, Expr, Program},
    eval::{self, Value as Pure},
    LangResult,
};
use serde_json::{json, Value};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub const MAX_EVENTS: usize = 65_536;
const MAX_SITES: usize = 400_000;
const PREVIEW_BYTES: usize = 1_048_576;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub declaration: Arc<str>,
    pub ordinal: usize,
    pub operation: &'static str,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    pub site: Site,
    /// Dynamic occurrence of this exact operation, starting at one.
    pub visit: usize,
    pub parent: Option<usize>,
    /// Exclusive end among events in entry order.
    pub end: usize,
    pub outcome: &'static str,
    pub value: Option<Value>,
}
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Trace {
    pub events: Vec<Event>,
    pub truncated: bool,
    pub omitted_values: usize,
}
struct Recorder {
    sites: HashMap<usize, (Site, usize)>,
    open: Option<usize>,
    limit: usize,
    bytes: usize,
    trace: Trace,
}
thread_local! {
    static LOCAL: RefCell<Option<Box<Recorder>>> = const {RefCell::new(None)};
}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        LOCAL.with(|slot| *slot.borrow_mut() = None);
    }
}

fn address<T>(x: &T) -> usize {
    std::ptr::from_ref(x) as usize
}

fn operation(e: &Expr) -> &'static str {
    match e {
        Expr::Var(_) => "read",
        Expr::Call(..) => "call",
        Expr::Method(..) => "method",
        Expr::Field(..) => "field",
        Expr::Binary(..) => "binary",
        Expr::Let(..) => "bind",
        Expr::Lambda(..) => "lambda",
        Expr::Try(_) => "try",
        Expr::Neg(_) => "negate",
        Expr::Record(..) => "record",
        Expr::Num(_)
        | Expr::Bool(_)
        | Expr::Float(_)
        | Expr::Double(_)
        | Expr::String(_)
        | Expr::Unit => "literal",
    }
}

impl Recorder {
    fn new(p: &Program, limit: usize) -> LangResult<Self> {
        if !(1..=MAX_EVENTS).contains(&limit) {
            return Err(format!("trace limit must be in 1..={MAX_EVENTS}"));
        }
        let mut sites = HashMap::new();
        for (name, roots) in crate::origins::bodies(p) {
            let declaration: Arc<str> = Arc::from(name);
            let mut ordinal = 0;
            for e in roots {
                crate::analysis::walk(e, |expr| {
                    if sites.len() < MAX_SITES {
                        sites.insert(
                            address(expr),
                            (
                                Site {
                                    declaration: declaration.clone(),
                                    ordinal,
                                    operation: operation(expr),
                                },
                                0,
                            ),
                        );
                    }
                    ordinal += 1;
                });
                if sites.len() >= MAX_SITES {
                    return Err("reference trace site limit exceeded".into());
                }
            }
        }
        Ok(Self {
            sites,
            open: None,
            limit,
            bytes: PREVIEW_BYTES,
            trace: Trace::default(),
        })
    }

    // Bind the live typed action nodes to the source behind that exact
    // checked body. Slot allocation and erased table receivers need no guess.
    fn bind(&mut self, body: &Body, id: usize, source: &Expr) -> LangResult<()> {
        let site = self
            .sites
            .remove(&address(source))
            .ok_or("missing trace source site")?;
        let node = body.nodes.get(id).ok_or("missing trace action node")?;
        self.sites.insert(address(node), site);
        for (child, expr) in body.source_children(id, source) {
            self.bind(body, child, expr)?;
        }
        Ok(())
    }
    fn action<'a>(
        &mut self,
        body: &Body,
        steps: &[Instruction],
        roots: &mut impl Iterator<Item = &'a Expr>,
    ) -> LangResult<()> {
        for step in steps {
            let e = roots.next().ok_or("missing trace action expression")?;
            match step {
                Instruction::Return(id)
                | Instruction::Eval(id)
                | Instruction::Let { value: id, .. }
                | Instruction::Emit { value: id, .. } => self.bind(body, *id, e)?,
                Instruction::If {
                    condition,
                    on_true,
                    on_false,
                } => {
                    self.bind(body, *condition, e)?;
                    self.action(body, on_true, roots)?;
                    self.action(body, on_false, roots)?;
                }
            }
        }
        Ok(())
    }
    fn run<T>(self, execute: impl FnOnce() -> T) -> LangResult<(T, Trace)> {
        if LOCAL.with(|s| s.borrow().is_some()) {
            return Err("nested reference observation".into());
        }
        LOCAL.with(|s| *s.borrow_mut() = Some(Box::new(self)));
        let _reset = Reset;
        let result = execute();
        let recorded = LOCAL
            .with(|s| s.borrow_mut().take())
            .ok_or("missing reference observation")?;
        Ok((result, recorded.trace))
    }
}

/// Observe an admitted pure call. Interpreter errors and the remaining fuel
/// have the same meaning as in eval::call_checked.
pub fn call(
    module: &CheckedModule,
    name: &str,
    args: Vec<Pure>,
    fuel: &mut u64,
    limit: usize,
) -> LangResult<(LangResult<Pure>, Trace)> {
    Recorder::new(module.program(), limit)?
        .run(|| eval::call_verified::<true>(module.program(), name, args, fuel))
}
impl Runtime {
    /// Executes exactly one ordinary transaction on this runtime. Use a
    /// restored private copy for side-effect-free debugger previews.
    pub fn observe_json(
        &mut self,
        name: &str,
        args: &Value,
        limit: usize,
    ) -> LangResult<(LangResult<super::Outcome>, Trace)> {
        let mut recorder = Recorder::new(&self.program, limit)?;
        let actions = crate::origins::bodies(&self.program).skip(self.program.functions.len());
        for (body, (_, roots)) in self.action_bodies.iter().zip(actions) {
            let mut roots = roots.into_iter();
            recorder.action(body, &body.instructions, &mut roots)?;
            if roots.next().is_some() {
                return Err("unused trace action expression".into());
            }
        }
        for (body, keep) in self.keep_bodies.iter().zip(&self.program.keeps) {
            recorder.bind(body, body.value.ok_or("missing keep root")?, &keep.value)?;
        }
        recorder.run(|| self.invoke_json_mode::<true>(name, args))
    }
}

#[inline(never)]
fn enter(key: usize) -> Option<usize> {
    LOCAL.with(|slot| {
        let mut state = slot.borrow_mut();
        let recording = state.as_mut()?;
        let index = recording.trace.events.len();
        if index == recording.limit {
            recording.trace.truncated = true;
            return None;
        }
        let (site, visit) = recording.sites.get_mut(&key)?;
        *visit += 1;
        recording.trace.events.push(Event {
            site: site.clone(),
            visit: *visit,
            parent: recording.open,
            end: index + 1,
            outcome: "entered",
            value: None,
        });
        recording.open = Some(index);
        Some(index)
    })
}

fn leave(index: usize, status: &'static str, preview: impl FnOnce() -> Option<Value>) {
    LOCAL.with(|slot| {
        let mut state = slot.borrow_mut();
        let Some(recording) = state.as_mut() else {
            return;
        };
        let end = recording.trace.events.len();
        let event = &mut recording.trace.events[index];
        event.end = end;
        event.outcome = status;
        recording.open = event.parent;
        if recording.bytes > 0 {
            if let Some(value) = preview() {
                let size = serde_json::to_vec(&value).map_or(usize::MAX, |v| v.len());
                if size <= recording.bytes.min(1024) {
                    recording.bytes -= size;
                    event.value = Some(value);
                    return;
                }
            }
        }
        recording.trace.omitted_values += 1;
    })
}

// Preflight before converting any list, record, string or large integer into
// JSON. A trace should not make an unbounded copy just to truncate it.
fn spend(left: &mut usize, n: usize) -> bool {
    if *left < n {
        return false;
    }
    *left -= n;
    true
}
fn small_state(v: &State, left: &mut usize) -> bool {
    if !spend(left, 1) {
        return false;
    }
    match v {
        State::List(xs) | State::Vector(xs) => xs.iter().all(|x| small_state(x, left)),
        State::Record(_, xs) => xs
            .iter()
            .all(|(k, v)| spend(left, k.len()) && small_state(v, left)),
        State::String(s) => spend(left, s.len()),
        State::Id(s, _) => spend(left, s.len()),
        State::Enum(s, n) => spend(left, s.len()) && spend(left, n.len()),
        State::Int(n) => n.bits() <= 512,
        State::Option(Some(v)) | State::Result(_, v) => small_state(v, left),
        State::Option(None)
        | State::Bool(_)
        | State::F32(_)
        | State::F64(_)
        | State::U32(_)
        | State::U64(_)
        | State::I32(_)
        | State::Unit => true,
    }
}
fn small_pure(v: &Pure, left: &mut usize) -> bool {
    if !spend(left, 1) {
        return false;
    }
    match v {
        Pure::List(xs) | Pure::Vector(xs) => xs.iter().all(|x| small_pure(x, left)),
        Pure::Record(_, xs) => xs
            .iter()
            .all(|(k, v)| spend(left, k.len()) && small_pure(v, left)),
        Pure::Opaque(v) => small_state(v, left),
        Pure::Buffer(_) | Pure::Map(_) => false,
        Pure::Bool(_)
        | Pure::F32(_)
        | Pure::F64(_)
        | Pure::U32(_)
        | Pure::U64(_)
        | Pure::I32(_) => true,
    }
}
fn preview(v: &Pure) -> Option<Value> {
    match v {
        Pure::Buffer(b) => Some(json!({"buffer_length":b.len()})),
        Pure::Map(m) => Some(json!({"map_length":m.len()})),
        _ => small_pure(v, &mut 128).then(|| v.json()),
    }
}

// The evaluator iterates over lexical continuations and tail calls. Preserve
// that constant native stack usage and close the logical frames together.
#[derive(Default)]
pub(crate) struct Continuations(Option<usize>);
impl Continuations {
    #[inline(always)]
    pub(crate) fn push(&mut self, e: &Expr) {
        let child = enter(address(e));
        if self.0.is_none() {
            self.0 = child;
        }
    }
    pub(crate) fn finish(&mut self, result: &LangResult<Pure>) {
        if let Some(first) = self.0.take() {
            close(first, Some(result));
        }
    }
}
impl Drop for Continuations {
    fn drop(&mut self) {
        if let Some(first) = self.0.take() {
            close(first, None);
        }
    }
}
fn close(first: usize, result: Option<&LangResult<Pure>>) {
    while let Some(i) = LOCAL
        .with(|s| s.borrow().as_ref()?.open)
        .filter(|i| *i >= first)
    {
        match result {
            Some(Ok(v)) => leave(i, "value", || preview(v)),
            Some(Err(e)) => leave(i, "error", || (e.len() <= 1024).then(|| json!(e))),
            None => leave(i, "error", || None),
        }
    }
}
pub(crate) fn read<'a>(e: &Expr, execute: impl FnOnce() -> Option<&'a Pure>) -> Option<&'a Pure> {
    let index = enter(address(e));
    let v = execute();
    if let Some(i) = index {
        leave(i, "value", || v.and_then(preview));
    }
    v
}

#[cold]
#[inline(never)]
pub(crate) fn evaluate(e: &Expr, execute: impl FnOnce() -> LangResult<Pure>) -> LangResult<Pure> {
    let index = enter(address(e));
    let result = execute();
    if let Some(i) = index {
        match &result {
            Ok(v) => leave(i, "value", || preview(v)),
            Err(error) => leave(i, "error", || (error.len() <= 1024).then(|| json!(error))),
        }
    }
    result
}
#[cold]
#[inline(never)]
pub(super) fn typed(node: &Node, execute: impl FnOnce() -> Exec<State>) -> Exec<State> {
    let index = enter(address(node));
    let result = execute();
    if let Some(i) = index {
        match &result {
            Ok(v) => leave(i, "value", || small_state(v, &mut 128).then(|| v.json())),
            Err(Failure::Abort(v)) => {
                leave(i, "abort", || small_state(v, &mut 128).then(|| v.json()))
            }
            Err(Failure::Host(e)) => leave(i, "error", || (e.len() <= 1024).then(|| json!(e))),
        }
    }
    result
}
