//! Bounded surface elaboration. Templates never enter executable core bytes.
use crate::{
    core::{Expr, Function, Program, Statement, Type},
    LangResult,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

// The default and restricted loaders keep the existing finite budgets.
// A trusted application may link the game, tools, graphics and tests at once.
// The executable core still has its own independent limits.
const MAX_ELABORATION_STEPS: usize = 6_400_000;
const MAX_NAME_VISITS: usize = 3_200_000;
const DEVELOPMENT_SCALE: usize = 4;
/// Surface expansion also visits intermediate scopes which disappear from
/// the checked program. Bound the walk before constructing deeper terms.
pub const MAX_ELABORATION_DEPTH: usize = 160;

#[derive(Clone, Default)]
pub struct SurfaceProgram {
    pub program: Program,
    pub aliases: BTreeMap<String, Type>,
    pub parameters: BTreeMap<String, Vec<String>>,
    pub applications: BTreeMap<String, (String, Vec<Type>)>,
    pub callback_types: BTreeMap<String, (Type, Type)>,
    pub payload_enums: BTreeMap<String, Vec<String>>,
    pub matches: BTreeMap<String, Vec<(String, String, Vec<String>)>>,
    pub constant_parameters: BTreeMap<String, BTreeSet<String>>,
    /// Source abstraction is an interface property, not a mathematical axiom.
    pub abstract_records: BTreeMap<String, String>,
    pub access_origins: BTreeMap<String, String>,
    /// `learn` holes, `ensures` guards and objectives, lowered before elaboration.
    pub holes: Vec<crate::holes::HoleSpec>,
    pub hole_guards: BTreeMap<String, Expr>,
    pub objectives: Vec<String>,
    /// `effect` and `task` declarations, lowered before learn holes.
    pub effects: Vec<crate::tasks::EffectSpec>,
    pub tasks: Vec<crate::tasks::TaskSpec>,
}

impl SurfaceProgram {
    pub fn mark_accesses(&mut self) -> LangResult<()> {
        self.mark_accesses_avoiding(&BTreeSet::new())
    }
    pub fn mark_accesses_avoiding(&mut self, names:&BTreeSet<String>) -> LangResult<()> {
        crate::abstraction::mark(&mut self.program, &mut self.access_origins, names)
    }
    pub fn elaborate(self) -> LangResult<Program> {
        self.elaborate_impl(None, MAX_ELABORATION_STEPS, MAX_NAME_VISITS)
    }

    /// Larger traversal budgets for the trusted development loader only.
    pub fn elaborate_for_development(self) -> LangResult<Program> {
        self.elaborate_impl(
            None,
            MAX_ELABORATION_STEPS * DEVELOPMENT_SCALE,
            MAX_NAME_VISITS * DEVELOPMENT_SCALE,
        )
    }
    /// Observe the ordinary elaborator without adding metadata to the program.
    pub fn elaborate_observed(self, origins: &mut crate::origins::Origins) -> LangResult<Program> {
        self.elaborate_impl(Some(origins), MAX_ELABORATION_STEPS, MAX_NAME_VISITS)
    }
    fn elaborate_impl(
        self,
        origins: Option<&mut crate::origins::Origins>,
        steps: usize,
        name_visits: usize,
    ) -> LangResult<Program> {
        // In an unoptimised build the recursive visitor retains the scratch
        // space of every expression variant. In particular, recursive
        // callback rejection and wide record updates must reach the depth
        // diagnostic even on a small test or editor worker stack.
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        {
            crate::nesting::with_headroom(16 << 20, move || self.elaborate_program(origins, steps, name_visits))
                .map_err(|e| format!("cannot start elaboration: {e}"))?
        }
        #[cfg(any(not(debug_assertions), target_arch = "wasm32"))]
        self.elaborate_program(origins, steps, name_visits)
    }
    fn elaborate_program(
        mut self,
        origins: Option<&mut crate::origins::Origins>,
        steps: usize,
        name_visits: usize,
    ) -> LangResult<Program> {
        if !self.effects.is_empty() || !self.tasks.is_empty() {
            let effects = std::mem::take(&mut self.effects);
            let tasks = std::mem::take(&mut self.tasks);
            crate::tasks::lower(&mut self, effects, tasks)?;
        }
        if !self.holes.is_empty() || !self.hole_guards.is_empty() || !self.objectives.is_empty() {
            let holes = std::mem::take(&mut self.holes);
            let guards = std::mem::take(&mut self.hole_guards);
            let objectives = std::mem::take(&mut self.objectives);
            crate::holes::lower(&mut self, holes, guards, objectives)?;
        }
        // Parsed modules have already resolved their own lexical calls. This
        // also covers source-law tools that construct a surface program directly.
        crate::contracts::collections::resolve(&mut self.program)?;
        // Hygiene only queries serials of generated names. Observe all the
        // same nodes, but avoid cloning and sorting unrelated identifiers.
        let mut reserved_fresh = BTreeSet::new();
        visit_surface_names(&self.program, name_visits, |name| {
            if let Some(serial) = fresh_serial(name) {
                reserved_fresh.insert(serial);
            }
        })?;
        let wide_arithmetic=crate::float64::needed(&self.program)
            || self.aliases.values().any(crate::float64::type_needed)
            || self.applications.values().any(|(_,ts)|ts.iter().any(crate::float64::type_needed))
            || self.callback_types.values().any(|(a,b)|crate::float64::type_needed(a)||crate::float64::type_needed(b));
        let mut e = Elaborator {
            origins,
            wide_arithmetic,
            template_slots: template_slots(&self.program.functions),
            templates: self.program.clone(),
            aliases: self.aliases,
            parameters: self.parameters,
            applications: self.applications,
            output: self.program,
            instances: BTreeMap::new(),
            pending_functions: Vec::new(),
            work: steps,
            prepared_records: BTreeMap::new(),
            locals: BTreeSet::new(),
            callback_types: self.callback_types,
            fresh: 0,
            local_types: BTreeMap::new(),
            payload_enums: self.payload_enums,
            matches: self.matches,
            instance_bases: BTreeMap::new(),
            constant_parameters: self.constant_parameters,
            arrays: BTreeMap::new(),
            reserved_fresh,
            abstract_records: self.abstract_records,
            access_origins: self.access_origins,
            in_action: false,
            length_helpers: BTreeMap::new(),
            context: std::cell::RefCell::new(None),
        };
        if e.parameters.len() + e.aliases.len() > 8192 {
            return Err("surface declaration limit exceeded".into());
        }
        fn callable(t: &Type, signatures: &BTreeMap<String, (Type, Type)>) -> bool {
            match t {
                Type::Named(n) => signatures.contains_key(n),
                Type::List(x) | Type::Buffer(x) | Type::Option(x) | Type::Vector(x, _) => {
                    callable(x, signatures)
                }
                Type::Map(a, b) | Type::Table(a, b) | Type::Result(a, b) => {
                    callable(a, signatures) || callable(b, signatures)
                }
                _ => false,
            }
        }
        if e.templates
            .functions
            .iter()
            .any(|f| callable(&f.result, &e.callback_types))
            || e.callback_types
                .values()
                .any(|(a, b)| callable(a, &e.callback_types)
                    || (callable(b, &e.callback_types)
                        && !matches!(b,Type::Named(n) if e.callback_types.contains_key(n))))
        {
            return Err("function values cannot escape or contain callable values".into());
        }
        let reserved = [
            "u32",
            "u64",
            "i32",
            "f32",
            "Int",
            "Bool",
            "String",
            "Unit",
            "List",
            "Option",
            "Result",
            "Table",
            "Buffer",
            "Map",
            "Array",
            "Vec2",
            "Vec3",
            "Vec4",
            "ArithmeticError",
        ];
        for n in e.aliases.keys() {
            if reserved.contains(&n.as_str())
                || e.templates.records.contains_key(n)
                || e.templates.enums.contains_key(n)
                || e.templates.ids.contains(n)
                || e.template_slots.contains_key(n)
                || e.templates.actions.iter().any(|a| &a.name == n)
                || e.templates
                    .states
                    .iter()
                    .chain(&e.templates.keeps)
                    .any(|d| &d.name == n)
                || e.templates.events.contains_key(n)
            {
                return Err(format!("duplicate or reserved alias {n}"));
            }
        }
        for (name, vars) in &e.parameters {
            let mut seen = BTreeSet::new();
            if vars.is_empty() || vars.len() > 16 || vars.iter().any(|n| !seen.insert(n)) {
                return Err(format!("invalid generic parameters for {name}"));
            }
            for n in vars {
                if reserved.contains(&n.as_str())
                    || e.aliases.contains_key(n)
                    || e.templates.records.contains_key(n)
                    || e.templates.enums.contains_key(n)
                    || e.templates.ids.contains(n)
                {
                    return Err(format!("generic parameter {n} shadows a type declaration"));
                }
            }
        }
        e.output.functions.retain(|f| {
            !e.parameters.contains_key(&f.name)
                && !f
                    .params
                    .iter()
                    .any(|(_, t)| matches!(t,Type::Named(n) if e.callback_types.contains_key(n)))
        });
        e.output.contracts.learning.adaptive.retain(|n| {
            !e.parameters.contains_key(n) && !e.templates.functions.iter().any(|f| &f.name == n &&
                f.params.iter().any(|(_,t)|matches!(t,Type::Named(n) if e.callback_types.contains_key(n))))
        });
        e.output.contracts.specifications.retain(|s|!e.parameters.contains_key(&s.name) && !s.params.iter().any(|(_,t)|matches!(t,Type::Named(n) if e.callback_types.contains_key(n))));
        e.output.contracts.implementations.retain(|i| e.output.contracts.specifications.iter().any(|s|s.name==i.specification));
        e.output
            .records
            .retain(|n, _| !e.parameters.contains_key(n));
        e.output.contracts.value_invariants.retain(|n, _| !e.parameters.contains_key(n));
        e.output.termination.measures.retain(|n,_| !e.parameters.contains_key(n));
        // Remove the output while walking to permit generated declarations.
        let mut p = std::mem::take(&mut e.output);
        e.context.get_mut().take();
        let env = BTreeMap::new();
        // Resolve every ordinary signature before any body, so a surface
        // operation can inspect the declared result of a later helper.
        for f in &mut p.functions {
            e.observe(&f.name,&f.name);
            for (_, t) in &mut f.params {
                *t = e.ty(t, &env, 0)?;
            }
            f.result = e.ty(&f.result, &env, 0)?;
            if let Some(&slot) = e.template_slots.get(&f.name).and_then(|v| v.first()) {
                let original = &mut e.templates.functions[slot];
                original.params = f.params.clone();
                original.result = f.result.clone();
                e.context.get_mut().take();
            }
        }
        for action in &mut p.actions {
            e.observe(&action.name,&action.name);
            for (_,ty) in &mut action.params{*ty=e.ty(ty,&env,0)?;}
            action.result=e.ty(&action.result,&env,0)?;
            if let Some(original)=e.templates.actions.iter_mut().find(|original|original.name==action.name){
                original.params=action.params.clone();original.result=action.result.clone();
                e.context.get_mut().take();
            }
        }
        // Bodies may project an array or alias through an ordinary record.
        // Resolve those field declarations in the shared inference context
        // before elaborating methods on projected values.
        for (name,fields) in &mut p.records {
            e.observe(name,name);
            for (_,ty) in fields.iter_mut(){*ty=e.ty(ty,&env,0)?;}
            e.templates.records.insert(name.clone(),fields.clone());
            e.context.get_mut().take();
        }
        // A nested ordinary record may have been resolved after the array
        // referring to it. Check ownership again against the complete fields.
        let context=e.program_context();
        for (element,_) in e.arrays.values(){
            if crate::local_collections::owned(element,&context){return Err("immutable arrays cannot own temporary storage".into());}
        }
        drop(context);
        for d in &mut p.states {
            e.observe(&d.name,&d.name);
            d.ty=e.ty(&d.ty,&env,0)?;
            e.expr(&mut d.value,&env,0)?;
        }
        e.observe("","");
        crate::contracts::cells::lower(&mut p)?;
        if let Some(o)=&mut e.origins { o.after_cells(&e.templates,&p); }
        e.templates.states=p.states.clone(); e.templates.keeps=p.keeps.clone();
        e.context.get_mut().take();
        for f in &mut p.functions {
            e.observe(&f.name,&f.name);
            e.function_body(f, &env, 0).map_err(|error|format!("function {}: {error}",f.name))?;
            if let Some(measure)=p.termination.measures.get_mut(&f.name) {
                e.measure(measure,f,&env,0)?;
            }
        }
        for a in &mut p.actions {
            e.observe(&a.name,&a.name);
            e.in_action = true;
            e.locals = a.params.iter().map(|(n, _)| n.clone()).collect();
            e.local_types = a.params.iter().cloned().collect();
            e.block(&mut a.body, &env, 0).map_err(|error|format!("action {}: {error}",a.name))?;
        }
        e.in_action = false;
        e.locals.clear();
        e.local_types.clear();
        for d in p.states.iter_mut().chain(&mut p.keeps) {
            e.observe(&d.name,&d.name);
            d.ty = e.ty(&d.ty, &env, 0)?;
            e.expr(&mut d.value, &env, 0)?;
        }
        for (name,t) in &mut p.events {
            e.observe(name,name);
            *t = e.ty(t, &env, 0)?;
        }
        e.observe("","");
        for r in &mut p.rules {
            for (_, t) in &mut r.params {
                *t = e.ty(t, &env, 0)?;
            }
            e.locals = r.params.iter().map(|(n, _)| n.clone()).collect();
            e.local_types = r.params.iter().cloned().collect();
            e.expr(&mut r.from, &env, 0)?;
            e.expr(&mut r.to, &env, 0)?;
        }
        for spec in &mut p.contracts.specifications {
            for (_, t) in &mut spec.params { *t=e.ty(t,&env,0)?; }
            spec.result=e.ty(&spec.result,&env,0)?;
            e.locals=spec.params.iter().map(|(n,_)|n.clone()).collect();
            e.locals.insert("result".into());
            e.local_types=spec.params.iter().cloned().collect();
            e.local_types.insert("result".into(),spec.result.clone());
            for predicate in spec.requires.iter_mut().chain(&mut spec.ensures) { e.expr(predicate,&env,0)?; }
        }
        e.locals.clear(); e.local_types.clear();
        for predicate in &mut p.contracts.invariants { e.expr(predicate,&env,0)?; }
        for (name, predicate) in &mut p.contracts.value_invariants {
            e.locals = BTreeSet::from(["value".into()]);
            e.local_types = BTreeMap::from([("value".into(), Type::Named(name.clone()))]);
            e.expr(predicate, &env, 0)?;
        }
        e.locals.clear(); e.local_types.clear();
        // Unused non-generic aliases must also resolve, including cycles.
        let names: Vec<_> = e
            .aliases
            .keys()
            .filter(|n| !e.parameters.contains_key(*n))
            .cloned()
            .collect();
        let mut unused = vec![];
        for n in names {
            e.observe(&n,&n);
            unused.push(e.ty(&Type::Named(n), &env, 0)?);
        }
        // Generic helper call graphs are not expression nesting. Process each
        // reserved instance once at its own lexical depth instead of recursively
        // elaborating a callee body on the caller's expression stack.
        let mut next_instance = 0;
        while next_instance < e.pending_functions.len() {
            let (index, mut function, bindings, base, args) =
                e.pending_functions[next_instance].clone();
            next_instance += 1;
            e.observe(&function.name,&base);
            e.function_body(&mut function, &bindings, 0)?;
            let instance = function.name.clone();
            if let Some(mut measure)=e.templates.termination.measures.get(&base).cloned() {
                e.measure(&mut measure,&function,&bindings,0)?;
                e.output.termination.measures.insert(instance.clone(),measure);
            }
            if e.templates.contracts.learning.adaptive.contains(&base) && !e.output.contracts.learning.adaptive.contains(&instance) {
                e.output.contracts.learning.adaptive.push(instance.clone());
            }
            e.replace_function(index, function);
            e.instance_contract(&base, &instance, &bindings, &args, 0)?;
        }
        e.observe("","");
        if !e.prepared_records.is_empty(){return Err("unconsumed record construction continuation".into());}
        p.contracts.learning.adaptive.extend(e.output.contracts.learning.adaptive);
        p.contracts.specifications.extend(e.output.contracts.specifications);
        p.contracts.implementations.extend(e.output.contracts.implementations);
        p.contracts.value_invariants.extend(e.output.contracts.value_invariants);
        p.termination.measures.extend(e.output.termination.measures);
        p.functions.extend(e.output.functions);
        p.records.extend(e.output.records);
        for t in unused {
            match t {
                Type::Table(k, v) => {
                    crate::statecheck::validate_type(&k, &p)?;
                    crate::statecheck::validate_type(&v, &p)?;
                }
                _ => crate::statecheck::validate_type(&t, &p)?,
            }
        }
        for implementation in &mut p.contracts.implementations { implementation.body.clear(); }
        crate::reverse_differentiation::expand(&mut p,&e.abstract_records)?;
        crate::differentiation::expand(&mut p,&e.abstract_records)?;
        crate::abstraction::check_and_strip(&mut p, &e.abstract_records, &e.access_origins)?;
        crate::contracts::values::install(&mut p)?;
        crate::contracts::install_guards(&mut p)?;
        Ok(p)
    }
}

struct PreparedRecord {
    name: String,
    fields: Vec<(String, Expr)>,
    projection_depth: usize,
    unused_prefixes: usize,
}

// A source name reserves a prefix only when it is that exact canonical
// decimal serial or a member of its underscore-delimited private namespace.
fn fresh_serial(name: &str) -> Option<usize> {
    let suffix = name.strip_prefix("__ink_surface_")?;
    let digits = suffix.split('_').next()?;
    let serial = digits.parse::<usize>().ok()?;
    (digits == serial.to_string()).then_some(serial)
}

struct Elaborator<'a> {
    origins: Option<&'a mut crate::origins::Origins>,
    wide_arithmetic: bool,
    templates: Program,
    // Positions survive signature elaboration. Keep all occurrences so
    // malformed duplicates retain first-match and any-match diagnostics.
    template_slots: BTreeMap<String, Vec<usize>>,
    aliases: BTreeMap<String, Type>,
    parameters: BTreeMap<String, Vec<String>>,
    applications: BTreeMap<String, (String, Vec<Type>)>,
    output: Program,
    instances: BTreeMap<String, String>,
    pending_functions: Vec<(usize, Function, BTreeMap<String, Type>, String, Vec<Type>)>,
    work: usize,
    // Private construction continuations for record-spread projections. Source
    // operands still elaborate in ordinary lexical order; these entries never
    // enter executable core or grant checking/rewrite authority.
    prepared_records: BTreeMap<String,PreparedRecord>,
    locals: BTreeSet<String>,
    callback_types: BTreeMap<String, (Type, Type)>,
    local_types: BTreeMap<String, Type>,
    fresh: usize,
    payload_enums: BTreeMap<String, Vec<String>>,
    matches: BTreeMap<String, Vec<(String, String, Vec<String>)>>,
    instance_bases: BTreeMap<String, String>,
    constant_parameters: BTreeMap<String, BTreeSet<String>>,
    arrays: BTreeMap<String, (Type, u32)>,
    reserved_fresh: BTreeSet<usize>,
    abstract_records: BTreeMap<String, String>,
    access_origins: BTreeMap<String, String>,
    in_action: bool,
    length_helpers: BTreeMap<Vec<u8>, String>,
    /// Templates plus generated functions/records, as inspected by type
    /// hints. Rebuilt on demand; generated declarations are appended in place.
    context: std::cell::RefCell<Option<std::rc::Rc<crate::declarations::HintProgram>>>,
}
fn template_slots(functions: &[Function]) -> BTreeMap<String, Vec<usize>> {
    let mut slots = BTreeMap::<String, Vec<usize>>::new();
    for (index, f) in functions.iter().enumerate() {
        slots.entry(f.name.clone()).or_default().push(index);
    }
    slots
}

impl Elaborator<'_> {
    fn named_template(&self, name: &str) -> Option<&Function> {
        let first = self.template_slots.get(name)?.first()?;
        self.templates.functions.get(*first)
    }

    fn takes_callback(&self, name: &str) -> bool {
        if self.callback_types.is_empty() {
            return false;
        }
        self.template_slots.get(name).is_some_and(|slots| {
            slots.iter().any(|&i| {
                self.templates.functions[i].params.iter().any(|(_, ty)| {
                    matches!(ty, Type::Named(n) if self.callback_types.contains_key(n))
                })
            })
        })
    }

    fn push_clause_template(&mut self, f: Function) {
        self.template_slots
            .entry(f.name.clone())
            .or_default()
            .push(self.templates.functions.len());
        self.templates.functions.push(f);
        self.context.get_mut().take();
    }

    fn remove_clause_template(&mut self, name: &str) {
        // Temporary clauses normally use a fresh name and nest like a stack.
        if self.templates.functions.last().is_some_and(|f| f.name == name)
            && self.template_slots.get(name).is_some_and(|v| v.len() == 1)
        {
            self.templates.functions.pop();
            self.template_slots.remove(name);
        } else {
            self.templates.functions.retain(|f| f.name != name);
            self.template_slots = template_slots(&self.templates.functions);
        }
        self.context.get_mut().take();
    }

    fn observe(&mut self,name:&str,base:&str) {
        if let Some(o)=&mut self.origins { o.begin(name,base); }
    }
    // These prefixes belonged to synthetic projections that no longer need
    // an expression walk. Advance their historical naming sequence in one
    // bounded range pass, without allocating unused strings/names. Generated
    // prefixes are monotonically allocated; only original source names can
    // reserve a future serial. Both allocation paths consult the same set.
    fn skip_fresh_prefixes(&mut self, count: usize) -> LangResult<()> {
        let mut end = self.fresh.checked_add(count).ok_or("surface fresh-name overflow")?;
        for serial in self.reserved_fresh.range(self.fresh..) {
            if *serial >= end { break; }
            end = end.checked_add(1).ok_or("surface fresh-name overflow")?;
        }
        self.fresh = end;
        Ok(())
    }
    fn next_fresh_serial(&mut self) -> usize {
        // The serial only advances. A name we generated earlier (including
        // its suffixed bindings) can never conflict with a future serial.
        while self.reserved_fresh.contains(&self.fresh) {
            self.fresh += 1;
        }
        let serial = self.fresh;
        self.fresh += 1;
        serial
    }
    fn fresh_prefix(&mut self) -> String {
        format!("__ink_surface_{}", self.next_fresh_serial())
    }
    fn step(&mut self, depth: usize) -> LangResult<()> {
        if depth > crate::nesting::limit(MAX_ELABORATION_DEPTH) || self.work == 0 {
            return Err(format!("surface elaboration budget exceeded (depth {depth}, remaining work {}, instances {})", self.work, self.instances.len()));
        }
        self.work -= 1;
        Ok(())
    }
    fn application(
        &mut self,
        key: &str,
        env: &BTreeMap<String, Type>,
        depth: usize,
        function: bool,
    ) -> LangResult<String> {
        self.step(depth)?;
        let (name, args) = self
            .applications
            .get(key)
            .ok_or("missing surface application")?
            .clone();
        let vars = self
            .parameters
            .get(&name)
            .ok_or_else(|| format!("{name} is not generic"))?
            .clone();
        if args.len() != vars.len() {
            return Err(format!("generic arity mismatch for {name}"));
        }
        let args = self.arguments(&name, &vars, &args, env, depth + 1)?;
        let bindings: BTreeMap<_, _> = vars.into_iter().zip(args.clone()).collect();
        let stamp = serde_json::to_vec(&(function, &name, &args)).map_err(|e| e.to_string())?;
        let instance = format!("__ink_instance_{:x}", Sha256::digest(&stamp));
        if self.instances.contains_key(&instance) {
            return Ok(instance);
        }
        if self.instances.len() >= 8192 {
            return Err("generic instance limit exceeded".into());
        }
        if self.template_slots.contains_key(&instance)
            || self.templates.records.contains_key(&instance)
        {
            return Err("generated instance name collision".into());
        }
        if function {
            let mut f = self.named_template(&name)
                .ok_or("generic application is not a function")?
                .clone();
            // Reserve before walking recursive bodies. The ordinary termination
            // checker subsequently checks all specialised call edges.
            self.instances.insert(instance.clone(), instance.clone());
            f.name = instance.clone();
            // Publish the concrete signature before its body so recursive calls
            // and callers can type their results. Body admission is deferred;
            // no unelaborated instance escapes SurfaceProgram::elaborate.
            for (_, t) in &mut f.params {
                *t = self.ty(t, &bindings, 0)?;
            }
            f.result = self.ty(&f.result, &bindings, 0)?;
            let index = self.output.functions.len();
            self.pending_functions.push((index, f.clone(), bindings, name, args));
            self.push_function(f);
        } else if let Some(fields) = self.templates.records.get(&name).cloned() {
            self.instances.insert(instance.clone(), instance.clone());
            self.instance_bases.insert(instance.clone(), name.clone());
            if let Some(owner)=self.abstract_records.get(&name).cloned() {
                self.abstract_records.insert(instance.clone(),owner);
            }
            let fields = fields
                .into_iter()
                .map(|(n, t)| Ok((n, self.ty(&t, &bindings, depth + 1)?)))
                .collect::<LangResult<Vec<_>>>()?;
            self.insert_record(instance.clone(), fields);
            if let Some(mut predicate) = self.templates.contracts.value_invariants.get(&name).cloned() {
                let locals = std::mem::replace(&mut self.locals, BTreeSet::from(["value".into()]));
                let types = std::mem::replace(&mut self.local_types,
                    BTreeMap::from([("value".into(), Type::Named(instance.clone()))]));
                self.expr(&mut predicate, &bindings, depth + 1)?;
                self.locals = locals; self.local_types = types;
                self.output.contracts.value_invariants.insert(instance.clone(), predicate);
            }
        } else if let Some(t) = self.aliases.get(&name).cloned() {
            // Alias instances return the canonical target, never a nominal type.
            let resolved = self.ty(&t, &bindings, depth + 1)?;
            let Type::Named(n) = resolved else {
                return Err("internal alias application in name context".into());
            };
            return Ok(n);
        } else {
            return Err("generic application is not a type".into());
        }
        Ok(instance)
    }
    fn instance_contract(&mut self,name:&str,instance:&str,bindings:&BTreeMap<String,Type>,args:&[Type],depth:usize)->LangResult<()> {
        if let Some(mut spec)=self.templates.contracts.specifications.iter().find(|s|s.name==name).cloned(){
            if spec.kind.is_some(){return Err("generic action specifications require concrete signatures".into());}
            spec.name=instance.into();
            for (_,t) in &mut spec.params{*t=self.ty(t,bindings,depth+1)?;}
            spec.result=self.ty(&spec.result,bindings,depth+1)?;
            let outer=std::mem::replace(&mut self.locals,spec.params.iter().map(|(n,_)|n.clone()).chain(std::iter::once("result".into())).collect());
            let outer_types=std::mem::replace(&mut self.local_types,spec.params.iter().cloned().chain(std::iter::once(("result".into(),spec.result.clone()))).collect());
            for e in spec.requires.iter_mut().chain(&mut spec.ensures){self.expr(e,bindings,depth+1)?;}
            self.locals=outer;self.local_types=outer_types;
            self.output.contracts.specifications.push(spec);
            let implementations=self.templates.contracts.implementations.iter().filter(|i|i.specification==name).cloned().collect::<Vec<_>>();
            for mut i in implementations {
                let key=self.fresh_prefix();self.applications.insert(key.clone(),(i.name.clone(),args.to_vec()));
                i.name=self.application(&key,&BTreeMap::new(),depth+1,true)?;
                i.specification=instance.into();i.body.clear();
                self.output.contracts.implementations.push(i);
            }
        } else if let Some(owner)=self.templates.contracts.implementations.iter().find(|i|i.name==name).map(|i|i.specification.clone()){
            let key=self.fresh_prefix();self.applications.insert(key.clone(),(owner,args.to_vec()));
            self.application(&key,&BTreeMap::new(),depth+1,true)?;
        }
        Ok(())
    }
    fn ty(&mut self, t: &Type, env: &BTreeMap<String, Type>, depth: usize) -> LangResult<Type> {
        self.step(depth)?;
        Ok(match t {
            Type::Named(n) if self.callback_types.contains_key(n) => {
                return Err("function values are restricted to nonescaping pure parameters".into())
            }
            Type::Named(n) if env.contains_key(n) => {
                // Substitution may grow the concrete type across deferred generic
                // bodies even when each template is shallow. Account for the
                // expanded argument before cloning, hashing or queuing it.
                let argument = &env[n];
                let mut pending = vec![(argument, depth)];
                while let Some((ty, level)) = pending.pop() {
                    self.step(level)?;
                    match ty {
                        Type::List(t) | Type::Option(t) | Type::Vector(t, _) | Type::Buffer(t) =>
                            pending.push((t, level + 1)),
                        Type::Map(k, v) | Type::Table(k, v) | Type::Result(k, v) => {
                            pending.push((k, level + 1));
                            pending.push((v, level + 1));
                        }
                        _ => {}
                    }
                }
                argument.clone()
            }
            Type::Named(n) if self.applications.contains_key(n) => {
                let (base, args) = self.applications[n].clone();
                if base == "Array" {
                    return Ok(Type::Named(self.array(&args, env, depth + 1)?));
                }
                if let Some(alias) = self.aliases.get(&base).cloned() {
                    let vars = self
                        .parameters
                        .get(&base)
                        .ok_or("alias is not generic")?
                        .clone();
                    if vars.len() != args.len() {
                        return Err("generic alias arity mismatch".into());
                    }
                    let args = self.arguments(&base, &vars, &args, env, depth + 1)?;
                    let bindings = vars.into_iter().zip(args).collect();
                    self.ty(&alias, &bindings, depth + 1)?
                } else {
                    Type::Named(self.application(n, env, depth + 1, false)?)
                }
            }
            Type::Named(n) if self.aliases.contains_key(n) => {
                if self.parameters.contains_key(n) {
                    return Err(format!("generic alias {n} requires type arguments"));
                }
                self.ty(&self.aliases[n].clone(), env, depth + 1)?
            }
            Type::Named(n) if self.parameters.contains_key(n) => {
                return Err(format!("generic type {n} requires type arguments"))
            }
            Type::List(x) => Type::List(Box::new(self.ty(x, env, depth + 1)?)),
            Type::Buffer(x) => Type::Buffer(Box::new(self.ty(x, env, depth + 1)?)),
            Type::Option(x) => Type::Option(Box::new(self.ty(x, env, depth + 1)?)),
            Type::Vector(x, n) => Type::Vector(Box::new(self.ty(x, env, depth + 1)?), *n),
            Type::Result(a, b) => Type::Result(
                Box::new(self.ty(a, env, depth + 1)?),
                Box::new(self.ty(b, env, depth + 1)?),
            ),
            Type::Map(a, b) => Type::Map(
                Box::new(self.ty(a, env, depth + 1)?),
                Box::new(self.ty(b, env, depth + 1)?),
            ),
            Type::Table(a, b) => Type::Table(
                Box::new(self.ty(a, env, depth + 1)?),
                Box::new(self.ty(b, env, depth + 1)?),
            ),
            _ => t.clone(),
        })
    }
    fn measure(&mut self,e:&mut Expr,f:&Function,env:&BTreeMap<String,Type>,depth:usize)->LangResult<()> {
        let outer=std::mem::replace(&mut self.locals,f.params.iter().map(|(n,_)|n.clone()).collect());
        let types=std::mem::replace(&mut self.local_types,f.params.iter().cloned().collect());
        let result=self.expr(e,env,depth+1);
        self.locals=outer;self.local_types=types;result
    }
    // Both ordinary functions and reserved generic instances have already
    // published concrete signatures before body traversal. Re-resolving those
    // signatures repeats bounded work and can reinterpret a concrete nominal
    // name in the template environment.
    fn function_body(
        &mut self,
        f: &mut Function,
        env: &BTreeMap<String, Type>,
        depth: usize,
    ) -> LangResult<()> {
        let outer = std::mem::replace(
            &mut self.locals,
            f.params.iter().map(|(n, _)| n.clone()).collect(),
        );
        let outer_types =
            std::mem::replace(&mut self.local_types, f.params.iter().cloned().collect());
        let result = self.expr(&mut f.body, env, depth + 1);
        self.locals = outer;
        self.local_types = outer_types;
        result
    }
    fn expr(&mut self, e: &mut Expr, env: &BTreeMap<String, Type>, depth: usize) -> LangResult<()> {
        if self.origins.is_none() {return self.expr_impl(e,env,depth);}
        if let Some(o)=&mut self.origins { o.enter(e); }
        let result=self.expr_impl(e,env,depth);
        if let Some(o)=&mut self.origins { o.leave(e,result.is_err()); }
        result
    }
    fn expr_impl(&mut self, e: &mut Expr, env: &BTreeMap<String, Type>, depth: usize) -> LangResult<()> {
        // Provenance wrappers have no computation or binder use. Preserve them
        // through specialisation without changing the ordinary elaboration's
        // fresh-name sequence or exposing them as executable declarations.
        if let Expr::Let(name,_,_,body)=e {
            if self.access_origins.contains_key(name) {
                return self.expr(body,env,depth);
            }
        }
        self.step(depth)?;
        let shadowed = matches!(e, Expr::Call(n, _)
            if self.locals.contains(n) || self.template_slots.contains_key(n));
        if !shadowed {
            // Reserve the same serial even when this is ordinary syntax.
            // Only an actual collection expansion needs the generated names.
            let serial = self.next_fresh_serial();
            if let Some(lowered) = crate::contracts::collections::lower(
                e, format_args!("__ink_surface_{serial}"),
            )? {
                *e = lowered;
                return self.expr(e, env, depth + 1);
            }
        }
        match e {
            Expr::Var(n) if env.get(n).and_then(constant).is_some() => {
                *e = Expr::Num(constant(&env[n]).unwrap() as u64);
            }
            Expr::Call(n, args) => {
                if let Some(prepared)=self.prepared_records.remove(n) {
                    if !args.is_empty(){return Err("record construction continuation arguments".into());}
                    // The constructor below established every projection's
                    // scope and concrete type before installing this private,
                    // unforgeable continuation under its hygienic lets. Reuse
                    // that result, retaining the old deepest nesting bound.
                    if depth + prepared.projection_depth > crate::nesting::limit(MAX_ELABORATION_DEPTH) {
                        return Err(format!("surface elaboration budget exceeded (depth {}, remaining work {}, instances {})",depth+prepared.projection_depth,self.work,self.instances.len()));
                    }
                    self.skip_fresh_prefixes(prepared.unused_prefixes)?;
                    *e=Expr::Record(prepared.name,prepared.fields);
                    return Ok(());
                }
                if self.matches.contains_key(n) {
                    *e = self.elaborate_match(n, args, env, depth + 1)?;
                    return self.expr(e, env, depth + 1);
                }
                let base = self.applications.get(n).map(|(n, _)| n).unwrap_or(n);
                if base == "array" {
                    let (_, types) = self
                        .applications
                        .get(n)
                        .ok_or("array needs explicit element type and length")?
                        .clone();
                    let target = self.array(&types, env, depth + 1)?;
                    let (_, length) = self.arrays[&target].clone();
                    let items = if args.len() == 1 {
                        if let Expr::Call(n, items) = &args[0] {
                            if n == "list" {
                                items.clone()
                            } else {
                                args.clone()
                            }
                        } else {
                            args.clone()
                        }
                    } else {
                        args.clone()
                    };
                    if items.len() != length as usize {
                        return Err("fixed array constructor length mismatch".into());
                    }
                    *e = Expr::Record(
                        target,
                        items
                            .into_iter()
                            .enumerate()
                            .map(|(i, x)| (format!("item{i}"), x))
                            .collect(),
                    );
                    return self.expr(e, env, depth + 1);
                }
                if self.takes_callback(base) {
                    for a in args.iter_mut() {self.expr(a,env,depth+1)?;}
                    *e=self.inline_callback_call(n,args,env,depth+1)?;
                    return self.expr(e,env,depth+1);
                }
                if self.applications.contains_key(n) {
                    *n = self.application(n, env, depth + 1, true)?;
                } else if self.parameters.contains_key(n) {
                    return Err(format!(
                        "generic function {n} requires explicit type arguments"
                    ));
                }
                if !self.template_slots.contains_key(n)
                    && self.collection_callbacks(n, args, env, depth + 1)? {
                    // Callback binders receive their fixed collection types
                    // before surface matches or callback specialization inspect them.
                } else {
                    for a in args { self.expr(a, env, depth + 1)?; }
                }
            }
            Expr::Record(n, fs) => {
                if let Type::Named(target) = self.ty(&Type::Named(n.clone()), env, depth + 1)? {
                    *n = target;
                } else {
                    return Err("record constructor requires a record type".into());
                }
                if fs.first().is_some_and(|(field, _)| field == "..") {
                    let fields = self.program_context().records.get(n).cloned()
                        .ok_or("record update requires a declared record type")?;
                    let prefix = self.fresh_prefix();
                    let base = format!("{prefix}_base");
                    let mut bindings = Vec::new();
                    let base_expression = if let Expr::Var(_) = &fs[0].1 {
                        // A variable can already have an overridden affine
                        // field consumed. Project only the remaining fields,
                        // just as an ordinary explicit constructor does.
                        let ty = self.with_context(|p| crate::check::infer(&fs[0].1, &self.local_types, p))?;
                        if ty != Type::Named(n.clone()) {
                            return Err("record update base type differs from constructor".into());
                        }
                        fs[0].1.clone()
                    } else {
                        bindings.push((base.clone(), Type::Named(n.clone()), fs[0].1.clone()));
                        Expr::Var(base)
                    };
                    let mut overrides = BTreeMap::new();
                    for (index, (field, value)) in fs.iter().skip(1).enumerate() {
                        let ty = fields.iter().find(|(name, _)| name == field)
                            .map(|(_, ty)| ty.clone())
                            .ok_or_else(|| format!("unknown record update field {field}"))?;
                        let local = format!("{prefix}_field{index}");
                        if overrides.insert(field.clone(), local.clone()).is_some() {
                            return Err(format!("duplicate record update field {field}"));
                        }
                        bindings.push((local, ty, value.clone()));
                    }
                    let fields = fields.into_iter().map(|(field, _)| {
                        let value = if let Some(local) = overrides.get(&field) {
                            Expr::Var(local.clone())
                        } else {
                            Expr::Field(Box::new(base_expression.clone()), field.clone())
                        };
                        (field, value)
                    }).collect::<Vec<_>>();
                    let direct=fields.iter().try_fold((0_usize,0_usize),|(deepest,prefixes),(_,value)|{
                        let (local,depth)=match value {
                            Expr::Var(local)=>(local,1),
                            Expr::Field(base,_)=>if let Expr::Var(local)=base.as_ref(){(local,2)}else{return None},
                            _=>return None,
                        };
                        (!env.contains_key(local) &&
                            (self.locals.contains(local)||bindings.iter().any(|(name,_,_)|name==local)))
                            .then_some((deepest.max(depth),prefixes+depth))
                    });
                    let mut body=if let Some((projection_depth,unused_prefixes))=direct {
                        // The spread prefix is already hygienic against every
                        // source name, including names with this suffix.
                        let marker=format!("{prefix}_record");
                        self.prepared_records.insert(marker.clone(),PreparedRecord{name:n.clone(),fields,projection_depth,unused_prefixes});
                        Expr::Call(marker,vec![])
                    }else{Expr::Record(n.clone(),fields)};
                    // Evaluate the base once, then overrides in written order.
                    // Ordinary typed lets/fields retain affine ownership checks;
                    // no record update operation enters executable core.
                    for (local, ty, value) in bindings.into_iter().rev() {
                        body = Expr::Let(local, Some(Box::new(ty)), Box::new(value), Box::new(body));
                    }
                    *e = body;
                    return self.expr(e, env, depth + 1);
                }
                for (_, a) in fs {
                    self.expr(a, env, depth + 1)?;
                }
            }
            Expr::Field(x, variant) => {
                if let Expr::Var(n) = x.as_ref() {
                    let target = if !self.locals.contains(n) {
                        match self.ty(&Type::Named(n.clone()), env, depth + 1)? {
                            Type::Named(n) => Some(n),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let base = target
                        .as_ref()
                        .map(|n| self.instance_bases.get(n).unwrap_or(n));
                    if base.is_some_and(|base| self.payload_enums.contains_key(base)) {
                        *e = self.payload_constructor(
                            target.as_ref().unwrap(),
                            variant,
                            &[],
                            env,
                            depth + 1,
                        )?;
                        return self.expr(e, env, depth + 1);
                    }
                }
                if let Expr::Var(n) = x.as_mut() {
                    if !self.locals.contains(n) && self.aliases.contains_key(n) {
                        if let Type::Named(target) =
                            self.ty(&Type::Named(n.clone()), env, depth + 1)?
                        {
                            *n = target;
                        }
                    }
                }
                self.expr(x, env, depth + 1)?;
            }
            Expr::Let(n, t, a, b) => {
                if let Some(t) = t {
                    **t = self.ty(t, env, depth + 1)?;
                }
                self.expr(a, env, depth + 1)?;
                let resolved = t.as_ref().map(|t| t.as_ref().clone()).or_else(|| {
                    self.value_hint(a, &self.program_context())
                });
                let old_type = resolved.and_then(|t| self.local_types.insert(n.clone(), t));
                let previous = self.locals.insert(n.clone());
                self.expr(b, env, depth + 1)?;
                if previous {
                    self.locals.remove(n);
                }
                if let Some(t) = old_type {
                    self.local_types.insert(n.clone(), t);
                } else {
                    self.local_types.remove(n);
                }
            }
            Expr::Lambda(n, x) => {
                let previous = self.locals.insert(n.clone());
                self.expr(x, env, depth + 1)?;
                if previous {
                    self.locals.remove(n);
                }
            }
            Expr::Neg(x) | Expr::Try(x) => self.expr(x, env, depth + 1)?,
            Expr::Binary(op, a, b) => {
                self.expr(a, env, depth + 1)?;
                self.expr(b, env, depth + 1)?;
                if op=="/" {
                    // Preserve the older F32 core spelling and fresh-name
                    // sequence. Wide selection is a type hint; ordinary whole
                    // checking still rejects mixed/invalid types and effects.
                    let wide=if self.wide_arithmetic {
                        let p=self.program_context();
                        let mut types=self.local_types.clone();
                        for d in p.states.iter().chain(&p.keeps){if !matches!(d.ty,Type::Table(..)){types.entry(d.name.clone()).or_insert_with(||d.ty.clone());}}
                        let hint=|e:&Expr|p.indexed(|| crate::check::hint(e, &types, &p))
                            .or_else(||self.value_hint(e,&p));
                        hint(a)==Some(Type::F64)||hint(b)==Some(Type::F64)
                    }else{false};
                    *e=Expr::Call(if wide{"f64_div"}else{"f32_div"}.into(),vec![*a.clone(),*b.clone()]);
                }
            }
            Expr::Method(x, variant, args) => {
                if let Expr::Var(n) = x.as_ref() {
                    let target = if !self.locals.contains(n) {
                        match self.ty(&Type::Named(n.clone()), env, depth + 1)? {
                            Type::Named(n) => Some(n),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let base = target
                        .as_ref()
                        .map(|n| self.instance_bases.get(n).unwrap_or(n));
                    if base.is_some_and(|base| self.payload_enums.contains_key(base)) {
                        *e = self.payload_constructor(
                            target.as_ref().unwrap(),
                            variant,
                            args,
                            env,
                            depth + 1,
                        )?;
                        return self.expr(e, env, depth + 1);
                    }
                }
                self.expr(x, env, depth + 1)?;
                if !self.method_callbacks(x, variant, args, env, depth + 1)? {
                    for a in args.iter_mut() { self.expr(a, env, depth + 1)?; }
                }
                if let Some(Type::Named(target)) =
                    self.with_context(|p| crate::check::infer(x, &self.local_types, p))
                        .ok().or_else(|| self.value_hint(x, &self.program_context()))
                {
                    if let Some((element, length)) = self.arrays.get(&target).cloned() {
                        let binder = self.fresh_prefix();
                        let fields: Vec<Expr> = (0..length)
                            .map(|i| {
                                Expr::Field(Box::new(Expr::Var(binder.clone())), format!("item{i}"))
                            })
                            .collect();
                        let body=match variant.as_str() {
                            "len" if args.is_empty()=>Expr::Let(format!("{binder}_length"),Some(Box::new(Type::U32)),Box::new(Expr::Num(length as u64)),Box::new(Expr::Var(format!("{binder}_length")))),
                            "values" if args.is_empty()=>Expr::Let(format!("{binder}_items"),Some(Box::new(Type::List(Box::new(element.clone())))),Box::new(Expr::Call("list".into(),fields)),Box::new(Expr::Var(format!("{binder}_items")))),
                            "at_or" if args.len()==2=>Expr::Method(Box::new(Expr::Let(format!("{binder}_items"),Some(Box::new(Type::List(Box::new(element.clone())))),Box::new(Expr::Call("list".into(),fields)),Box::new(Expr::Var(format!("{binder}_items"))))),"at_or".into(),args.clone()),
                            "with" if args.len()==2=>{
                                let index=format!("{binder}_index");let value=format!("{binder}_replacement");
                                let fields=fields.into_iter().enumerate().map(|(i,old)|(format!("item{i}"),Expr::Call("choose".into(),vec![Expr::Binary("==".into(),Box::new(Expr::Var(index.clone())),Box::new(Expr::Num(i as u64))),Expr::Var(value.clone()),old]))).collect();
                                Expr::Let(index,Some(Box::new(Type::U32)),Box::new(args[0].clone()),Box::new(Expr::Let(value,Some(Box::new(element)),Box::new(args[1].clone()),Box::new(Expr::Record(target.clone(),fields)))))
                            },
                            _=>return Err("array supports len(), values(), at_or(index,fallback), with(index,value)".into()),
                        };
                        *e = Expr::Let(
                            binder,
                            Some(Box::new(Type::Named(target))),
                            x.clone(),
                            Box::new(body),
                        );
                        return self.expr(e, env, depth + 1);
                    }
                }
            }
            _ => (),
        }
        if self.in_action {
            self.lift_pure_region(e)?;
        }
        Ok(())
    }
    fn scoped_callback(&mut self, e:&mut Expr, inputs:&[Type], env:&BTreeMap<String,Type>, depth:usize)->LangResult<()> {
        self.step(depth)?;
        let (Some((input,rest)), Expr::Lambda(name,body)) = (inputs.split_first(), &mut *e) else {
            return self.expr(e,env,depth+1);
        };
        let newly_bound=self.locals.insert(name.clone());
        let old=self.local_types.insert(name.clone(),input.clone());
        let result=self.scoped_callback(body,rest,env,depth+1);
        if newly_bound {self.locals.remove(name);}
        if let Some(t)=old {self.local_types.insert(name.clone(),t);}else{self.local_types.remove(name);}
        result
    }
    fn collection_callbacks(&mut self,name:&str,args:&mut [Expr],env:&BTreeMap<String,Type>,depth:usize)->LangResult<bool> {
        let callbacks=match (name,args.len()) {
            ("foldl"|"foldr"|"repeat"|"parallel_map",3)=>vec![2],
            ("repeat_until"|"fold_until",4)=>vec![2,3],
            _=>return Ok(false),
        };
        for (i,arg) in args.iter_mut().enumerate() {if !callbacks.contains(&i) {self.expr(arg,env,depth+1)?;}}
        let p=self.program_context();
        let first=self.value_hint(&args[0],&p);
        // Unsuffixed literals and polymorphic constructors may receive their
        // accumulator type from the enclosing result. Do not pre-empt that
        // later contextual check with their standalone default carrier.
        let mut seed=&args[1];
        while let Expr::Let(n,_,_,body)=seed {
            if !self.access_origins.contains_key(n) {break;} seed=body;
        }
        let definite=matches!(seed,Expr::Var(_)|Expr::Record(..)|Expr::Float(_)|Expr::Bool(_)|Expr::String(_)|Expr::Unit)
            || matches!(seed,Expr::Call(n,_) if p.indexed(|| crate::declarations::function(&p,n).is_some()));
        let initial=if definite {self.value_hint(seed,&p)}else{None};
        drop(p);
        for i in callbacks {
            let inputs=match (name,i,&first,&initial) {
                ("foldl"|"foldr"|"fold_until",_,Some(Type::List(item)),Some(acc))=>Some(vec![*item.clone(),acc.clone()]),
                ("repeat",_,_,Some(acc)) | ("repeat_until",3,_,Some(acc))=>Some(vec![Type::U32,acc.clone()]),
                ("repeat_until",2,_,Some(acc))=>Some(vec![acc.clone()]),
                ("parallel_map",_,Some(Type::List(item)),_)=>Some(vec![Type::U32,*item.clone()]),
                _=>None,
            };
            if let Some(inputs)=inputs {self.scoped_callback(&mut args[i],&inputs,env,depth+1)?;}
            else {self.expr(&mut args[i],env,depth+1)?;}
        }
        Ok(true)
    }
    fn method_callbacks(&mut self,receiver:&Expr,name:&str,args:&mut [Expr],env:&BTreeMap<String,Type>,depth:usize)->LangResult<bool> {
        let Some(input)=self.value_hint(receiver,&self.program_context()) else {return Ok(false)};
        let scopes=match (&input,name,args.len()) {
            (Type::List(t)|Type::Buffer(t),"map"|"filter",1)=>vec![(0,vec![*t.clone()])],
            (Type::List(t)|Type::Buffer(t),"map_parallel",2)=>vec![(1,vec![Type::U32,*t.clone()])],
            (Type::List(t)|Type::Buffer(t),"map_indexed",1)=>vec![(0,vec![Type::U32,*t.clone()])],
            (Type::List(t),"zip",2)=>match self.value_hint(&args[0],&self.program_context()) {
                Some(Type::List(other))=>vec![(1,vec![*t.clone(),*other])],_=>return Ok(false),
            },
            (Type::Buffer(t),"borrow_range",3)=>vec![(2,vec![Type::Buffer(t.clone())])],
            (Type::Buffer(t),"split_at",2)=>vec![(1,vec![Type::Buffer(t.clone()),Type::Buffer(t.clone())])],
            (Type::Option(t),"map",1)|(Type::Result(t,_),"map",1)=>vec![(0,vec![*t.clone()])],
            (Type::Result(_,t),"map_err",1)=>vec![(0,vec![*t.clone()])],
            (Type::Option(t),"fold",2)=>vec![(0,vec![*t.clone()]),(1,vec![Type::Unit])],
            (Type::Result(a,b),"fold",2)=>vec![(0,vec![*a.clone()]),(1,vec![*b.clone()])],
            _=>return Ok(false),
        };
        for (i,arg) in args.iter_mut().enumerate() {if !scopes.iter().any(|(j,_)|*j==i) {self.expr(arg,env,depth+1)?;}}
        for (i,inputs) in scopes {self.scoped_callback(&mut args[i],&inputs,env,depth+1)?;}
        Ok(true)
    }
    /// Hints only select generated helper signatures. Whole-module action
    /// checking still establishes argument types, capabilities and effects.
    fn value_hint(&self, e: &Expr, p: &crate::declarations::HintProgram) -> Option<Type> {
        p.indexed(|| {
            crate::reverse_differentiation::hint(e, p)
                .or_else(|| crate::differentiation::hint(e, p))
                .or_else(|| crate::check::infer(e, &self.local_types, p).ok())
                .or_else(|| crate::statecheck::expression_type_hint(p, e, &self.local_types).ok())
                .or_else(|| {
                    if let Expr::Call(name, _) = e {
                        p.actions.iter().find(|a| &a.name == name).map(|a| a.result.clone())
                    } else {
                        None
                    }
                })
        })
    }
    /// An action can pass a table read, a callback-local list or even the
    /// result of a change. Keep that argument in its original scope. Only
    /// the pure list operation belongs in the generated function.
    fn lift_list_length(&mut self, name: &mut String, args: &[Expr]) -> LangResult<()> {
        let [input] = args else {
            return Err("length expects one list".into());
        };
        let Some(list @ Type::List(_)) = self.value_hint(input, &self.program_context()) else {
            return Err("length expects one list".into());
        };
        let key = serde_json::to_vec(&list).map_err(|e| e.to_string())?;
        if let Some(helper) = self.length_helpers.get(&key) {
            name.clone_from(helper);
            return Ok(());
        }
        let helper = self.fresh_prefix();
        let parameter = format!("{helper}_items");
        self.push_function(Function {
            name: helper.clone(),
            params: vec![(parameter.clone(), list)],
            result: Type::U32,
            body: Expr::Call("length".into(), vec![Expr::Var(parameter)]),
        });
        self.length_helpers.insert(key, helper.clone());
        *name = helper;
        Ok(())
    }
    /// General pure compute regions in actions use the same checked helper
    /// boundary as handwritten pure functions. Owned temporaries stay inside;
    /// input actions and state observations remain in the caller's order.
    fn lift_pure_region(&mut self,e:&mut Expr)->LangResult<()> {
        let eligible=match e {
            Expr::Call(name, args) if name == "length" => return self.lift_list_length(name, args),
            Expr::Call(n,_)=>["foldl","foldr","fold_until","repeat","repeat_until","parallel_map"].contains(&n.as_str()),
            Expr::Method(_,n,_)=>["freeze","borrow_range","split_at"].contains(&n.as_str()),
            _=>false,
        };
        if !eligible {return Ok(());}
        let p=self.program_context();
        let Ok(result)=p.indexed(|| crate::check::infer(e, &self.local_types, &p)) else {return Ok(());};
        if crate::local_collections::owned(&result,&p) {return Ok(());}
        let free=free_variables(e,&BTreeSet::new());
        let params=self.local_types.iter().filter(|(n,_)|free.contains(*n))
            .map(|(n,t)|(n.clone(),t.clone())).collect::<Vec<_>>();
        if params.iter().any(|(_,t)|crate::local_collections::owned(t,&p)) {return Ok(());}
        let env=params.iter().cloned().collect();
        p.indexed(|| crate::check::infer_as(e, &env, &p, &result))?;
        drop(p);
        let name=self.fresh_prefix();
        self.push_function(Function{name:name.clone(),params:params.clone(),result,body:e.clone()});
        *e=Expr::Call(name,params.into_iter().map(|(n,_)|Expr::Var(n)).collect());
        Ok(())
    }
    fn with_context<T>(&self, f: impl FnOnce(&Program) -> T) -> T {
        let p = self.program_context();
        p.indexed(|| f(&p))
    }

    fn program_context(&self) -> std::rc::Rc<crate::declarations::HintProgram> {
        self.context.borrow_mut().get_or_insert_with(|| {
            let mut p = self.templates.clone();
            p.functions.extend(self.output.functions.clone());
            p.records.extend(self.output.records.clone());
            std::rc::Rc::new(crate::declarations::HintProgram::new(p))
        }).clone()
    }
    // Generated declarations follow the templates in the context, exactly as
    // a rebuild would place them. A snapshot still held elsewhere is left
    // untouched: `make_mut` then copies before appending.
    fn push_function(&mut self, f: Function) {
        if let Some(p) = self.context.get_mut() {
            std::rc::Rc::make_mut(p).push(f.clone());
        }
        self.output.functions.push(f);
    }
    fn replace_function(&mut self, index: usize, f: Function) {
        let position = self.templates.functions.len() + index;
        match self.context.get_mut() {
            Some(p) if p.functions.get(position).is_some_and(|g| g.name == f.name) => {
                std::rc::Rc::make_mut(p).replace(position, f.clone());
            }
            stale => { stale.take(); }
        }
        self.output.functions[index] = f;
    }
    fn insert_record(&mut self, name: String, fields: Vec<(String, Type)>) {
        if let Some(p) = self.context.get_mut() {
            std::rc::Rc::make_mut(p).insert_record(name.clone(), fields.clone());
        }
        self.output.records.insert(name, fields);
    }
    fn arguments(
        &mut self,
        name: &str,
        vars: &[String],
        args: &[Type],
        env: &BTreeMap<String, Type>,
        depth: usize,
    ) -> LangResult<Vec<Type>> {
        if vars.len() != args.len() {
            return Err("generic argument count mismatch".into());
        }
        let kinds = self
            .constant_parameters
            .get(name)
            .cloned()
            .unwrap_or_default();
        vars.iter()
            .zip(args)
            .map(|(var, t)| {
                let t = if let Type::Named(n) = t {
                    env.get(n).unwrap_or(t).clone()
                } else {
                    t.clone()
                };
                if kinds.contains(var) {
                    if constant(&t).is_none() {
                        return Err("constant parameter requires a literal u32 argument".into());
                    }
                    Ok(t)
                } else {
                    if constant(&t).is_some() {
                        return Err("type parameter cannot receive a constant".into());
                    }
                    self.ty(&t, env, depth + 1)
                }
            })
            .collect()
    }
    fn array(
        &mut self,
        args: &[Type],
        env: &BTreeMap<String, Type>,
        depth: usize,
    ) -> LangResult<String> {
        self.step(depth)?;
        if args.len() != 2 {
            return Err("Array requires element type and constant length".into());
        }
        let element = self.ty(&args[0], env, depth + 1)?;
        if crate::local_collections::owned(&element, &self.program_context()) {
            return Err("immutable arrays cannot own temporary storage".into());
        }
        let n = if let Type::Named(name) = &args[1] {
            env.get(name).unwrap_or(&args[1])
        } else {
            &args[1]
        };
        let n = constant(n).ok_or("Array length requires a constant u32")?;
        if n > 64 {
            return Err("fixed array capacity exceeds 64 elements".into());
        }
        let name = format!(
            "__ink_array_{:x}",
            Sha256::digest(serde_json::to_vec(&(&element, n)).map_err(|e| e.to_string())?)
        );
        if !self.arrays.contains_key(&name) {
            self.work = self
                .work
                .checked_sub(n as usize + 1)
                .ok_or("array elaboration budget exceeded")?;
            if self.templates.records.contains_key(&name) {
                return Err("generated array name collision".into());
            }
            self.insert_record(
                name.clone(),
                (0..n)
                    .map(|i| (format!("item{i}"), element.clone()))
                    .collect(),
            );
            self.arrays.insert(name.clone(), (element, n));
        }
        Ok(name)
    }
    fn payload_constructor(
        &mut self,
        name: &str,
        variant: &str,
        args: &[Expr],
        env: &BTreeMap<String, Type>,
        depth: usize,
    ) -> LangResult<Expr> {
        self.step(depth)?;
        let Type::Named(target) = self.ty(&Type::Named(name.into()), env, depth + 1)? else {
            return Err("payload enum type".into());
        };
        let base = self.instance_bases.get(&target).unwrap_or(&target);
        let variants = self
            .payload_enums
            .get(base)
            .ok_or("unknown payload enum")?
            .clone();
        let index = variants
            .iter()
            .position(|v| v == variant)
            .ok_or("unknown payload variant")?;
        let p = self.program_context();
        let mut sum = &p.records[&target][0].1;
        for _ in 0..index {
            let Type::Result(_, b) = sum else {
                return Err("payload enum encoding".into());
            };
            sum = b;
        }
        let t = if index + 1 == variants.len() {
            sum
        } else {
            let Type::Result(a, _) = sum else {
                return Err("payload enum encoding".into());
            };
            a
        };
        let Type::Named(payload) = t else {
            return Err("payload record encoding".into());
        };
        let fields = &p.records[payload];
        if fields.len() != args.len() {
            return Err("payload constructor argument count mismatch".into());
        }
        let mut value = Expr::Record(
            payload.clone(),
            fields
                .iter()
                .zip(args)
                .map(|((n, _), a)| (n.clone(), a.clone()))
                .collect(),
        );
        if index + 1 != variants.len() {
            value = Expr::Call("Ok".into(), vec![value]);
        }
        for _ in 0..index {
            value = Expr::Call("Err".into(), vec![value]);
        }
        Ok(Expr::Record(target, vec![("payload".into(), value)]))
    }
    fn elaborate_match(
        &mut self,
        name: &str,
        args: &[Expr],
        env: &BTreeMap<String, Type>,
        depth: usize,
    ) -> LangResult<Expr> {
        self.step(depth)?;
        let arms = self.matches[name].clone();
        if args.len() != arms.len() + 1 {
            return Err("match image arity".into());
        }
        let mut input = args[0].clone();
        self.expr(&mut input, env, depth + 1)?;
        let p = self.program_context();
        let input_type = p.indexed(|| crate::check::infer(&input, &self.local_types, &p))?;
        let (root, variants, payload) = match &input_type {
            Type::Named(n)
                if self
                    .payload_enums
                    .contains_key(self.instance_bases.get(n).unwrap_or(n)) =>
            {
                let base = self.instance_bases.get(n).unwrap_or(n).clone();
                (base.clone(), self.payload_enums[&base].clone(), true)
            }
            Type::Named(n) if p.enums.contains_key(n) => (n.clone(), p.enums[n].clone(), false),
            Type::Option(_) => (String::new(), vec!["Some".into(), "None".into()], true),
            Type::Result(..) => (String::new(), vec!["Ok".into(), "Err".into()], true),
            Type::Bool => (String::new(), vec!["true".into(), "false".into()], false),
            _ => return Err("match requires an enum, Option, Result or Bool".into()),
        };
        let mut ordered = BTreeMap::new();
        for ((arm_root, variant, binders), body) in arms.iter().zip(&args[1..]) {
            let mut arm_root = arm_root.clone();
            for _ in 0..64 {
                if let Some(Type::Named(alias)) = self.aliases.get(&arm_root) {
                    arm_root = self
                        .applications
                        .get(alias)
                        .map(|(base, _)| base)
                        .unwrap_or(alias)
                        .clone();
                } else {
                    break;
                }
            }
            if arm_root != root
                || !variants.contains(variant)
                || ordered
                    .insert(variant.clone(), (binders.len(), body.clone()))
                    .is_some()
            {
                return Err("unknown or duplicate match arm".into());
            }
        }
        if ordered.len() != variants.len() {
            return Err("match must exhaustively cover every variant".into());
        }
        let binder = self.fresh_prefix();
        let variable = Expr::Var(binder.clone());
        fn peel(count: usize, body: &Expr) -> LangResult<(Vec<String>, Expr)> {
            let mut b = body;
            let mut ns = vec![];
            for _ in 0..count {
                let Expr::Lambda(n, x) = b else {
                    return Err("match pattern binder image".into());
                };
                ns.push(n.clone());
                b = x;
            }
            Ok((ns, b.clone()))
        }
        let mut branches = vec![];
        let sum = if root.is_empty() {
            input_type.clone()
        } else if payload {
            p.records[match &input_type {
                Type::Named(n) => n,
                _ => unreachable!(),
            }][0]
                .1
                .clone()
        } else {
            input_type.clone()
        };
        let mut current = sum.clone();
        for (i, variant) in variants.iter().enumerate() {
            let (count, expression) = &ordered[variant];
            let (names, mut body) = peel(*count, expression)?;
            let parameter = self.fresh_prefix();
            let ty = if root.is_empty() {
                match &input_type {
                    Type::Option(t) if i == 0 => *t.clone(),
                    Type::Option(_) => Type::Unit,
                    Type::Result(a, _) if i == 0 => *a.clone(),
                    Type::Result(_, b) => *b.clone(),
                    _ => input_type.clone(),
                }
            } else if payload {
                if i + 1 == variants.len() {
                    current.clone()
                } else {
                    let Type::Result(a, b) = &current else {
                        return Err("match payload encoding".into());
                    };
                    let t = *a.clone();
                    current = *b.clone();
                    t
                }
            } else {
                Type::Unit
            };
            if !root.is_empty() && payload {
                let Type::Named(n) = &ty else {
                    return Err("match payload record".into());
                };
                let fields = &p.records[n];
                if fields.len() != names.len() {
                    return Err("match payload binder count mismatch".into());
                }
                for (n, (field, t)) in names.iter().zip(fields).rev() {
                    body = Expr::Let(
                        n.clone(),
                        Some(Box::new(t.clone())),
                        Box::new(Expr::Field(
                            Box::new(Expr::Var(parameter.clone())),
                            field.clone(),
                        )),
                        Box::new(body),
                    );
                }
            } else if root.is_empty() && payload {
                let expected = if variants[i] == "None" { 0 } else { 1 };
                if names.len() != expected {
                    return Err("match variant binder count mismatch".into());
                }
                if let Some(n) = names.first() {
                    body = Expr::Let(
                        n.clone(),
                        Some(Box::new(ty)),
                        Box::new(Expr::Var(parameter.clone())),
                        Box::new(body),
                    );
                }
            } else if !names.is_empty() {
                return Err("nonpayload match arms cannot bind values".into());
            }
            branches.push((parameter, body));
        }
        let body = if payload {
            let mut input = if root.is_empty() {
                variable
            } else {
                Expr::Field(Box::new(variable), "payload".into())
            };
            if root.is_empty() {
                Expr::Method(
                    Box::new(input),
                    "fold".into(),
                    branches
                        .into_iter()
                        .map(|(n, b)| Expr::Lambda(n, Box::new(b)))
                        .collect(),
                )
            } else {
                fn chain(value: Expr, branches: &[(String, Expr)]) -> Expr {
                    let (n, b) = &branches[0];
                    if branches.len() == 1 {
                        return Expr::Let(n.clone(), None, Box::new(value), Box::new(b.clone()));
                    }
                    let rest = format!("{n}_rest");
                    Expr::Method(
                        Box::new(value),
                        "fold".into(),
                        vec![
                            Expr::Lambda(n.clone(), Box::new(b.clone())),
                            Expr::Lambda(
                                rest.clone(),
                                Box::new(chain(Expr::Var(rest), &branches[1..])),
                            ),
                        ],
                    )
                }
                input = chain(input, &branches);
                input
            }
        } else {
            let mut body = branches.last().unwrap().1.clone();
            for (i, (_, branch)) in branches[..branches.len() - 1].iter().enumerate().rev() {
                let tag = if root.is_empty() {
                    Expr::Bool(i == 0)
                } else {
                    Expr::Field(Box::new(Expr::Var(root.clone())), variants[i].clone())
                };
                body = Expr::Call(
                    "choose".into(),
                    vec![
                        Expr::Binary("==".into(), Box::new(variable.clone()), Box::new(tag)),
                        branch.clone(),
                        body,
                    ],
                );
            }
            body
        };
        Ok(Expr::Let(
            binder,
            Some(Box::new(input_type)),
            Box::new(input),
            Box::new(body),
        ))
    }
    fn inline_callback_call(&mut self,key:&str,args:&[Expr],env:&BTreeMap<String,Type>,depth:usize)->LangResult<Expr> {
        let (name,type_args)=self.applications.get(key).cloned().unwrap_or((key.into(),vec![]));
        let owner=self.templates.contracts.implementations.iter().find(|i|i.name==name).map(|i|i.specification.clone()).unwrap_or(name.clone());
        let Some(spec)=self.templates.contracts.specifications.iter().find(|s|s.name==owner).cloned() else{return self.inline_callback_call_raw(key,args,env,depth);};
        let prefix=self.fresh_prefix();let target=format!("{prefix}_spec");
        let vars=self.parameters.get(&owner).cloned().unwrap_or_default();
        let types=self.arguments(&owner,&vars,&type_args,env,depth+1)?;
        let bindings=vars.into_iter().zip(types).collect();
        let result=self.ty(&spec.result,&bindings,depth+1)?;
        let mut free=BTreeSet::new();for a in args{free.extend(free_variables(a,&BTreeSet::new()));}
        let params=self.local_types.iter().filter(|(n,_)|free.contains(*n)).map(|(n,t)|(n.clone(),t.clone())).collect::<Vec<_>>();
        let mut requires=vec![];let mut ensures=vec![];
        for (post,clauses) in [(false,&spec.requires),(true,&spec.ensures)] {
            for clause in clauses {
                let helper=self.fresh_prefix();let mut ps=spec.params.clone();let mut actual=args.to_vec();
                if post{ps.push(("result".into(),spec.result.clone()));actual.push(Expr::Var("result".into()));}
                self.push_clause_template(Function {
                    name: helper.clone(),
                    params: ps,
                    result: Type::Bool,
                    body: clause.clone(),
                });
                if let Some(vars)=self.parameters.get(&owner).cloned(){self.parameters.insert(helper.clone(),vars);}
                if let Some(cs)=self.constant_parameters.get(&owner).cloned(){self.constant_parameters.insert(helper.clone(),cs);}
                let helper_key=self.fresh_prefix();self.applications.insert(helper_key.clone(),(helper.clone(),type_args.clone()));
                let old=self.local_types.insert("result".into(),result.clone());
                let value=self.inline_callback_call_raw(&helper_key,&actual,env,depth+1)?;
                if let Some(t)=old{self.local_types.insert("result".into(),t);}else{self.local_types.remove("result");}
                self.remove_clause_template(&helper);
                self.parameters.remove(&helper);
                self.constant_parameters.remove(&helper);
                if post{ensures.push(value)}else{requires.push(value)}
            }
        }
        self.output.contracts.specifications.push(crate::contracts::Specification{name:target.clone(),kind:None,params:params.clone(),result:result.clone(),reads:vec![],writes:vec![],emits:vec![],requires,ensures});
        let candidates=self.templates.contracts.implementations.iter().filter(|i|i.specification==owner).map(|i|i.name.clone()).collect::<Vec<_>>();
        let mut selected=target.clone();
        for (index,candidate) in std::iter::once(owner.clone()).chain(candidates).enumerate(){
            let candidate_key=self.fresh_prefix();self.applications.insert(candidate_key.clone(),(candidate.clone(),type_args.clone()));
            let body=self.inline_callback_call_raw(&candidate_key,args,env,depth+1)?;
            let concrete=if index==0{target.clone()}else{format!("{prefix}_impl{index}")};
            if candidate==name{selected=concrete.clone();}
            self.push_function(Function{name:concrete.clone(),params:params.clone(),result:result.clone(),body});
            if index>0{self.output.contracts.implementations.push(crate::contracts::Implementation{name:concrete,specification:target.clone(),body:vec![]});}
        }
        Ok(Expr::Call(selected,params.iter().map(|(n,_)|Expr::Var(n.clone())).collect()))
    }
    fn inline_callback_call_raw(
        &mut self,
        key: &str,
        args: &[Expr],
        env: &BTreeMap<String, Type>,
        depth: usize,
    ) -> LangResult<Expr> {
        self.step(depth)?;
        let (name, type_args) = self
            .applications
            .get(key)
            .cloned()
            .unwrap_or((key.into(), vec![]));
        let vars = self.parameters.get(&name).cloned().unwrap_or_default();
        if vars.len() != type_args.len() {
            return Err("callback template requires explicit matching type arguments".into());
        }
        let types = self.arguments(&name, &vars, &type_args, env, depth + 1)?;
        let bindings: BTreeMap<_, _> = vars.into_iter().zip(types).collect();
        let f = self.named_template(&name)
            .ok_or("missing callback function")?
            .clone();
        if args.len() != f.params.len() {
            return Err("callback argument count mismatch".into());
        }
        let prefix = self.fresh_prefix();
        let mut names: BTreeMap<String, String> = f
            .params
            .iter()
            .enumerate()
            .map(|(i, (n, _))| (n.clone(), format!("{prefix}_p{i}")))
            .collect();
        let mut serial = 0;
        let mut body = hygienic(&f.body, &mut names, &prefix, &mut serial, &self.access_origins);
        let mut values = vec![];
        let mut callbacks = BTreeMap::new();
        for (i, ((_, t), arg)) in f.params.iter().zip(args).enumerate() {
            let parameter = format!("{prefix}_p{i}");
            if let Type::Named(n) = t {
                if let Some((input, output)) = self.callback_types.get(n).cloned() {
                    let mut inputs = vec![self.ty(&input, &bindings, depth + 1)?];
                    let mut output = output;
                    while let Type::Named(next) = &output {
                        let Some((input, result)) = self.callback_types.get(next).cloned() else {break;};
                        if inputs.len() >= 16 {return Err("callback arity limit exceeded".into());}
                        inputs.push(self.ty(&input, &bindings, depth + 1)?);
                        output = result;
                    }
                    let output = self.ty(&output, &bindings, depth + 1)?;
                    let lambda = match arg {
                        Expr::Lambda(n, b) => {
                            for capture in free_variables(b, &[n.clone()].into_iter().collect()) {
                                if let Some(t)=self.local_types.get(&capture).filter(|t|crate::local_collections::owned(t,&self.templates)) {
                                    // Specialization is nonescaping. Admit a captured
                                    // owner only when the general affine walk proves
                                    // this callback borrows it without consuming fields.
                                    let wrapped=Expr::Lambda(capture.clone(),Box::new(arg.clone()));
                                    let mut parameters=vec![t.clone()];parameters.extend(inputs.clone());
                                    let mut scope=self.local_types.clone();scope.remove(&capture);
                                    let loans=self.with_context(|p| crate::local_collections::callback_parameter_loans(&wrapped, &scope, p, &parameters, &output))?;
                                    if !loans[0] {return Err("callbacks cannot consume captured owned temporary storage".into());}
                                }
                            }
                            arg.clone()
                        }
                        Expr::Var(n) if self.template_slots.contains_key(n) => {
                            let names=(0..inputs.len()).map(|i|format!("{prefix}_argument{i}")).collect::<Vec<_>>();
                            let mut lambda=Expr::Call(n.clone(),names.iter().map(|n|Expr::Var(n.clone())).collect());
                            for n in names.into_iter().rev(){lambda=Expr::Lambda(n,Box::new(lambda));}
                            lambda
                        }
                        _ => {
                            return Err(
                                "callback requires a literal pure lambda or named pure function"
                                    .into(),
                            )
                        }
                    };
                    let mut types = self.local_types.clone();
                    let mut body=&lambda;
                    for input in &inputs {
                        let Expr::Lambda(n, next) = body else {return Err("callback lambda arity mismatch".into());};
                        types.insert(n.clone(), input.clone());
                        body=next;
                    }
                    self.with_context(|p| crate::check::infer_as(body, &types, p, &output))?;
                    callbacks.insert(parameter, (inputs, output, lambda));
                    continue;
                }
            }
            values.push((parameter, self.ty(t, &bindings, depth + 1)?, arg.clone()));
        }
        substitute_callbacks(&mut body, &callbacks, &prefix, &mut serial)?;
        // Annotating the result prevents callback specialisation from weakening
        // the declared signature. All generated code receives ordinary checks.
        let result = self.ty(&f.result, &bindings, depth + 1)?;
        let n = format!("{prefix}_result");
        body = Expr::Let(
            n.clone(),
            Some(Box::new(result)),
            Box::new(body),
            Box::new(Expr::Var(n)),
        );
        for (n, t, a) in values.into_iter().rev() {
            body = Expr::Let(n, Some(Box::new(t)), Box::new(a), Box::new(body));
        }
        // Resolve template annotations before entering the caller environment.
        self.expr(&mut body, &bindings, depth + 1)?;
        Ok(body)
    }
    fn block(
        &mut self,
        body: &mut [Statement],
        env: &BTreeMap<String, Type>,
        depth: usize,
    ) -> LangResult<()> {
        self.step(depth)?;
        let outer = self.locals.clone();
        let outer_types = self.local_types.clone();
        for s in body {
            match s {
                Statement::Let(n, t, e) => {
                    if let Some(t) = t {
                        *t = self.ty(t, env, depth + 1)?;
                    }
                    self.expr(e, env, depth + 1)?;
                    self.locals.insert(n.clone());
                    if let Some(t) = t.clone().or_else(|| {
                        self.value_hint(e, &self.program_context())
                    }) {
                        self.local_types.insert(n.clone(), t);
                    }
                }
                Statement::Return(e) | Statement::Emit(_, e) | Statement::Expr(e) => {
                    self.expr(e, env, depth + 1)?
                }
                Statement::If(c, a, b) => {
                    self.expr(c, env, depth + 1)?;
                    self.block(a, env, depth + 1)?;
                    self.block(b, env, depth + 1)?;
                }
            }
        }
        self.locals = outer;
        self.local_types = outer_types;
        Ok(())
    }
}

fn hygienic(
    e: &Expr,
    names: &mut BTreeMap<String, String>,
    prefix: &str,
    serial: &mut usize,
    origins: &BTreeMap<String,String>,
) -> Expr {
    if let Expr::Let(name,annotation,initial,body)=e {
        if origins.contains_key(name) {
            return Expr::Let(name.clone(),annotation.clone(),
                Box::new(hygienic(initial,names,prefix,serial,origins)),
                Box::new(hygienic(body,names,prefix,serial,origins)));
        }
    }
    let rename = |n: &String, names: &BTreeMap<String, String>| names.get(n).unwrap_or(n).clone();
    match e {
        Expr::Var(n) => Expr::Var(rename(n, names)),
        Expr::Call(n, a) => Expr::Call(
            rename(n, names),
            a.iter()
                .map(|a| hygienic(a, names, prefix, serial, origins))
                .collect(),
        ),
        Expr::Let(n, t, a, b) => {
            let a = hygienic(a, names, prefix, serial, origins);
            let mut local = names.clone();
            let fresh = format!("{prefix}_v{}", *serial);
            *serial += 1;
            local.insert(n.clone(), fresh.clone());
            Expr::Let(
                fresh,
                t.clone(),
                Box::new(a),
                Box::new(hygienic(b, &mut local, prefix, serial, origins)),
            )
        }
        Expr::Lambda(n, b) => {
            let mut local = names.clone();
            let fresh = format!("{prefix}_v{}", *serial);
            *serial += 1;
            local.insert(n.clone(), fresh.clone());
            Expr::Lambda(fresh, Box::new(hygienic(b, &mut local, prefix, serial, origins)))
        }
        Expr::Neg(x) => Expr::Neg(Box::new(hygienic(x, names, prefix, serial, origins))),
        Expr::Try(x) => Expr::Try(Box::new(hygienic(x, names, prefix, serial, origins))),
        Expr::Field(x, n) => Expr::Field(Box::new(hygienic(x, names, prefix, serial, origins)), n.clone()),
        Expr::Method(x, n, a) => Expr::Method(
            Box::new(hygienic(x, names, prefix, serial, origins)),
            n.clone(),
            a.iter()
                .map(|a| hygienic(a, names, prefix, serial, origins))
                .collect(),
        ),
        Expr::Binary(n, a, b) => Expr::Binary(
            n.clone(),
            Box::new(hygienic(a, names, prefix, serial, origins)),
            Box::new(hygienic(b, names, prefix, serial, origins)),
        ),
        Expr::Record(n, fs) => Expr::Record(
            n.clone(),
            fs.iter()
                .map(|(n, a)| (n.clone(), hygienic(a, names, prefix, serial, origins)))
                .collect(),
        ),
        _ => e.clone(),
    }
}
fn free_variables(e: &Expr, bound: &BTreeSet<String>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    match e {
        Expr::Var(n) => {
            if !bound.contains(n) {
                out.insert(n.clone());
            }
        }
        Expr::Let(n, _, a, b) => {
            out.extend(free_variables(a, bound));
            let mut local = bound.clone();
            local.insert(n.clone());
            out.extend(free_variables(b, &local));
        }
        Expr::Lambda(n, b) => {
            let mut local = bound.clone();
            local.insert(n.clone());
            out.extend(free_variables(b, &local));
        }
        Expr::Neg(x) | Expr::Try(x) | Expr::Field(x, _) => out.extend(free_variables(x, bound)),
        Expr::Call(_, a) => {
            for a in a {
                out.extend(free_variables(a, bound));
            }
        }
        Expr::Method(x, _, a) => {
            out.extend(free_variables(x, bound));
            for a in a {
                out.extend(free_variables(a, bound));
            }
        }
        Expr::Binary(_, a, b) => {
            out.extend(free_variables(a, bound));
            out.extend(free_variables(b, bound));
        }
        Expr::Record(_, fs) => {
            for (_, a) in fs {
                out.extend(free_variables(a, bound));
            }
        }
        _ => (),
    }
    out
}
fn substitute_callbacks(
    e: &mut Expr,
    callbacks: &BTreeMap<String, (Vec<Type>, Type, Expr)>,
    prefix: &str,
    serial: &mut usize,
) -> LangResult<()> {
    let wrap = |signature: &(Vec<Type>, Type, Expr), serial: &mut usize| -> Expr {
        let (inputs, output, lambda) = signature;
        let mut body=lambda;
        let mut params=vec![];
        for input in inputs {
            let Expr::Lambda(n,next)=body else {unreachable!()};
            let argument=format!("{prefix}_c{}",*serial);*serial+=1;
            params.push((argument,n.clone(),input.clone()));
            body=next;
        }
        let result = format!("{prefix}_c{}", *serial);
        *serial += 1;
        let mut body=Expr::Let(result.clone(),Some(Box::new(output.clone())),Box::new(body.clone()),Box::new(Expr::Var(result)));
        for (argument,n,input) in params.iter().rev() {
            body=Expr::Let(n.clone(),Some(Box::new(input.clone())),Box::new(Expr::Var(argument.clone())),Box::new(body));
        }
        // Keep all lambdas adjacent: fixed collection operations consume
        // curried callbacks without introducing a runtime closure carrier.
        for (argument,_,_) in params.into_iter().rev(){body=Expr::Lambda(argument,Box::new(body));}
        body
    };
    match e {
        Expr::Call(n, args) if callbacks.contains_key(n) => {
            let inputs=&callbacks[n].0;
            if args.len() != inputs.len() {
                return Err("pure callback argument count mismatch".into());
            }
            for arg in args.iter_mut(){substitute_callbacks(arg, callbacks, prefix, serial)?;}
            let wrapped=wrap(&callbacks[n],serial);
            let mut body=&wrapped;
            let mut values=vec![];
            for (input,arg) in inputs.iter().zip(args.iter()) {
                let Expr::Lambda(n,next)=body else {unreachable!()};
                values.push((n.clone(),input.clone(),arg.clone()));body=next;
            }
            let mut body=body.clone();
            for (n,input,arg) in values.into_iter().rev(){body=Expr::Let(n,Some(Box::new(input)),Box::new(arg),Box::new(body));}
            *e=body;
            // Do not substitute inside caller lambda bodies, whose lexical
            // names belong to a different environment.
            return Ok(());
        }
        Expr::Var(n) if callbacks.contains_key(n) => {
            *e = wrap(&callbacks[n], serial);
            return Ok(());
        }
        Expr::Let(_, _, a, b) | Expr::Binary(_, a, b) => {
            substitute_callbacks(a, callbacks, prefix, serial)?;
            substitute_callbacks(b, callbacks, prefix, serial)?;
        }
        Expr::Neg(x) | Expr::Try(x) | Expr::Field(x, _) | Expr::Lambda(_, x) => {
            substitute_callbacks(x, callbacks, prefix, serial)?
        }
        Expr::Call(_, a) => {
            for a in a {
                substitute_callbacks(a, callbacks, prefix, serial)?;
            }
        }
        Expr::Method(x, _, a) => {
            substitute_callbacks(x, callbacks, prefix, serial)?;
            for a in a {
                substitute_callbacks(a, callbacks, prefix, serial)?;
            }
        }
        Expr::Record(_, fs) => {
            for (_, a) in fs {
                substitute_callbacks(a, callbacks, prefix, serial)?;
            }
        }
        _ => (),
    }
    Ok(())
}
fn constant(t: &Type) -> Option<u32> {
    if let Type::Named(n) = t {
        n.strip_prefix("__ink_constant_")?.parse().ok()
    } else {
        None
    }
}

fn visit_surface_names(
    p: &Program,
    mut remaining: usize,
    mut visit: impl FnMut(&str),
) -> LangResult<()> {
    // Literal leaves cannot reserve an identifier. Do not enqueue them for a
    // second visit; ordinary elaboration/checking still processes every value.
    // All name-bearing forms and their children retain the existing bound.
    fn push<'a>(work:&mut Vec<&'a Expr>,e:&'a Expr){
        if !matches!(e,Expr::Num(_)|Expr::Float(_)|Expr::Double(_)|Expr::Bool(_)|Expr::String(_)|Expr::Unit){work.push(e);}
    }
    let mut expressions = vec![];
    let mut statements = vec![];
    for f in &p.functions {
        visit(&f.name);
        for (n, _) in &f.params {
            visit(n);
        }
        push(&mut expressions,&f.body);
    }
    for a in &p.actions {
        visit(&a.name);
        for (n, _) in &a.params {
            visit(n);
        }
        statements.extend(&a.body);
    }
    for d in p.states.iter().chain(&p.keeps) {
        visit(&d.name);
        push(&mut expressions,&d.value);
    }
    for r in &p.rules {
        for (n, _) in &r.params {
            visit(n);
        }
        push(&mut expressions,&r.from);
        push(&mut expressions,&r.to);
    }
    while let Some(s) = statements.pop() {
        remaining = remaining
            .checked_sub(1)
            .ok_or("surface node budget exceeded")?;
        match s {
            Statement::Let(n, _, e) | Statement::Emit(n, e) => {
                visit(n);
                push(&mut expressions,e);
            }
            Statement::Return(e) | Statement::Expr(e) => push(&mut expressions,e),
            Statement::If(c, a, b) => {
                push(&mut expressions,c);
                statements.extend(a);
                statements.extend(b);
            }
        }
    }
    while let Some(e) = expressions.pop() {
        remaining = remaining
            .checked_sub(1)
            .ok_or("surface node budget exceeded")?;
        match e {
            Expr::Var(n) => {
                visit(n);
            }
            Expr::Let(n, _, a, b) => {
                visit(n);
                push(&mut expressions,a);
                push(&mut expressions,b);
            }
            Expr::Lambda(n, b) => {
                visit(n);
                push(&mut expressions,b);
            }
            Expr::Neg(x) | Expr::Try(x) | Expr::Field(x, _) => push(&mut expressions,x),
            Expr::Binary(_, a, b) => {push(&mut expressions,a);push(&mut expressions,b);},
            Expr::Call(n, args) => {
                visit(n);
                for a in args{push(&mut expressions,a);}
            }
            Expr::Method(x, _, args) => {
                push(&mut expressions,x);
                for a in args{push(&mut expressions,a);}
            }
            Expr::Record(n, fields) => {
                visit(n);
                for (_,e)in fields{push(&mut expressions,e);}
            }
            _ => (),
        }
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::CheckedModule;

    #[test]
    fn template_positions_keep_duplicate_names_in_declaration_order() {
        let mut functions = large_surface(129).program.functions;
        for i in [0usize, 64, 128] {
            functions[i].name = "repeated".into();
        }
        let slots = template_slots(&functions);
        for f in &functions {
            let linear = functions.iter().enumerate()
                .filter_map(|(i, g)| (g.name == f.name).then_some(i))
                .collect::<Vec<_>>();
            assert_eq!(slots.get(&f.name), Some(&linear));
        }
        assert_eq!(slots["repeated"], vec![0, 64, 128]);
        assert!(!slots.contains_key("absent"));
    }

    #[test]
    fn collection_prefixes_preserve_reserved_and_unused_serials() {
        let p = crate::syntax::parse(r#"module Hygiene;
            fn keep(__ink_surface_0_item:u32)->u32{return __ink_surface_0_item;}
            fn unique<T>(x:T)->T{return x;}
            fn local()->u32{return unique<u32>(keep(7));}
            fn all_values(xs:List<u32>)->Bool{return unique_by(xs,fn(n)=>n);}
            fn same(xs:List<u32>,ys:List<u32>)->Bool{return multiset(xs)==multiset(ys);}
        "#).unwrap();
        // The serial is part of the program image. It advances even for a
        // prefix that never needs formatting, but skips a shadowed call.
        for (function, expected) in [
            ("all_values", "__ink_surface_4_left"),
            ("same", "__ink_surface_26_left"),
        ] {
            let f = p.functions.iter().find(|f| f.name == function).unwrap();
            assert!(matches!(&f.body, Expr::Let(name, ..) if name == expected), "{function}");
        }
        CheckedModule::from_source(p).unwrap();
    }

    #[test]
    fn temporary_callback_clauses_leave_later_specializations_intact() {
        let p = crate::syntax::parse(r#"module CallbackBodies;
            spec fn apply<T>(x:T,f:fn(T)->T)->T requires x==x; ensures result==f(x);
            implementation direct for apply {return f(x);}
            fn increment(x:u32)->u32{return apply<u32>(x,fn(n)=>n+1);}
            fn twice(x:u32)->u32{return apply<u32>(x,fn(n)=>n*2);}
            fn after(x:u32)->u32{return increment(twice(x));}
        "#).unwrap();
        let checked = CheckedModule::from_source(p).unwrap();
        let value = crate::eval::call_checked(
            &checked, "after", vec![crate::eval::Value::U32(3)], &mut 100_000,
        ).unwrap();
        assert_eq!(value.json(), serde_json::json!(7));
    }

    fn large_surface(count: usize) -> SurfaceProgram {
        let parameter_type = Type::Option(Box::new(Type::List(Box::new(Type::Result(
            Box::new(Type::U64),
            Box::new(Type::U64),
        )))));
        let params: Vec<_> = (0..16)
            .map(|i| (format!("argument_{i}"), parameter_type.clone()))
            .collect();
        let functions = (0..count)
            .map(|i| Function {
                name: format!("entry_{i}"),
                params: params.clone(),
                result: Type::U64,
                body: Expr::Num(i as u64),
            })
            .collect();
        SurfaceProgram {
            program: Program {
                module: "LargeSurface".into(),
                functions,
                ..Program::default()
            },
            ..SurfaceProgram::default()
        }
    }

    #[test]
    fn composed_surface_programs_fit_the_executable_budget() {
        let module = CheckedModule::from_source(large_surface(900).elaborate().unwrap()).unwrap();
        let restored = CheckedModule::from_bytes(&module.bytes().unwrap()).unwrap();
        assert_eq!(restored.program().functions.len(), 900);
    }

    #[test]
    fn elaborating_types_still_spends_a_bounded_budget() {
        // Use the actual traversal with a small budget. Making a test input
        // larger than a whole game's budget would allocate millions of nodes.
        let module=CheckedModule::from_source(large_surface(1400).elaborate().unwrap()).unwrap();
        assert_eq!(module.program().functions.len(),1400);
        assert!(large_surface(2800).elaborate().is_ok());
        // Each function alone has 16 nested parameter types.
        assert!(large_surface(1).elaborate_impl(None, 256, MAX_NAME_VISITS).is_ok());
        let error = large_surface(1).elaborate_impl(None, 16, MAX_NAME_VISITS).unwrap_err();
        assert!(error.contains("surface elaboration budget exceeded"), "{error}");
    }

    #[test]
    fn name_collection_skips_literal_leaves_but_keeps_all_identifier_forms(){
        let mut args=vec![Expr::Num(0);100_001];
        args.extend([
            Expr::Float(0),Expr::Double(0),Expr::Bool(false),Expr::String("__ink_surface_0".into()),Expr::Unit,
            Expr::Var("__ink_surface_1".into()),
            Expr::Let("__ink_surface_2_base".into(),None,Box::new(Expr::Num(1)),Box::new(Expr::Var("local".into()))),
            Expr::Lambda("__ink_surface_3".into(),Box::new(Expr::Var("lambda_body".into()))),
            Expr::Neg(Box::new(Expr::Var("negated".into()))),
            Expr::Try(Box::new(Expr::Var("tried".into()))),
            Expr::Field(Box::new(Expr::Var("receiver".into())),"not_a_variable".into()),
            Expr::Binary("+".into(),Box::new(Expr::Var("left".into())),Box::new(Expr::Var("right".into()))),
            Expr::Method(Box::new(Expr::Var("list".into())),"not_a_variable".into(),vec![Expr::Var("argument".into())]),
            Expr::Record("RecordType".into(),vec![("not_a_variable".into(),Expr::Var("field_value".into()))]),
        ]);
        let mut p=large_surface(1).program;
        p.functions[0].params=vec![("parameter".into(),Type::U32)];
        p.functions[0].body=Expr::Call("callee".into(),args);
        let expected=["entry_0","parameter","callee","__ink_surface_1","__ink_surface_2_base","local","__ink_surface_3","lambda_body","negated","tried","receiver","left","right","list","argument","RecordType","field_value"].into_iter().map(str::to_owned).collect();
        let mut names = BTreeSet::new();
        visit_surface_names(&p, MAX_NAME_VISITS, |name| { names.insert(name.to_owned()); }).unwrap();
        assert_eq!(names, expected);
    }

    #[test]
    fn serials_reserve_exact_names_and_underscore_suffixes_only() {
        let mut names: Vec<_> = ["__ink_surface_00", "__ink_surface_07_more",
            "__ink_surface_02_", "__ink_surface_+4", "__ink_surface_",
            "__ink_surface_8x", "before__ink_surface_9", "__ink_surface_10_",
            "__ink_surface_999999999999999999999999999999"]
            .into_iter().map(str::to_owned).collect();
        for k in (1..4096).step_by(3) {
            names.push(format!("__ink_surface_{k}"));
        }
        for k in (5..4096).step_by(7) {
            names.push(format!("__ink_surface_{k}_argument_9"));
        }
        let reserved: BTreeSet<_> = names.iter().filter_map(|s| fresh_serial(s)).collect();
        let occupied: BTreeSet<_> = names.into_iter().collect();
        for serial in 0..4097 {
            let prefix = format!("__ink_surface_{serial}");
            let scoped = format!("{prefix}_");
            let conflict = occupied.contains(&prefix)
                || occupied.range(scoped.clone()..).next().is_some_and(|s| s.starts_with(&scoped));
            assert_eq!(reserved.contains(&serial), conflict, "{prefix}");
        }
    }

    #[test]
    fn name_bearing_nodes_still_exhaust_the_collection_bound(){
        let mut p=large_surface(1).program;
        p.functions[0].body=Expr::Call("callee".into(),vec![Expr::Var("same_name".into());64]);
        assert!(visit_surface_names(&p,65, |_| {}).is_ok());
        assert_eq!(visit_surface_names(&p,64, |_| {}).unwrap_err(),"surface node budget exceeded");
    }
}
