//! Literal execution of sealed, source-bound typed actions. No rewrite search or
//! representation policy. Evaluation order and local bindings are tree edges
//! and resolved slot indices; the source AST is not reconstructed for execution.
use super::*;
use crate::action_ir::{Body, ExprType, Instruction, Kind, NodeId, SlotId};
type Frame = Vec<Option<Value>>;

impl Runtime {
    pub(super) fn typed_action<const RECORD: bool>(
        &mut self,
        index: usize,
        args: Vec<Value>,
        nested: bool,
    ) -> Exec<Value> {
        self.tick()?;
        let body = self.action_bodies[index].clone();
        let a = &self.program.actions[index];
        let kind = a.kind.clone();
        let result_type = a.result.clone();
        if args.len() != a.params.len() {
            return Err("argument count mismatch".into());
        }
        let mut slots = vec![None; body.slots.len()];
        for (i, (v, (_, t))) in args.into_iter().zip(&a.params).enumerate() {
            slots[i] = Some(self.coerce(v, t)?);
        }
        let result = match self.typed_block::<RECORD>(&body, &body.instructions, &mut slots) {
            Err(Failure::Abort(error))
                if kind == ActionKind::Query && matches!(result_type, Type::Result(..)) =>
            {
                Value::Result(false, Box::new(error))
            }
            result => result?.ok_or("missing return")?,
        };
        let result = self.coerce(result, &result_type)?;
        if nested && kind == ActionKind::Change && matches!(result_type, Type::Result(..)) {
            let result = match result {
                Value::Result(true, value) => Ok(value),
                Value::Result(false, error) => Err(error),
                _ => return Err("change did not return Result".into()),
            };
            return match crate::transaction::nested_change(result) {
                Ok(Ok(value)) => Ok(Value::Result(true, value)),
                Err(error) => Err(Failure::Abort(*error)),
                Ok(Err(_)) => unreachable!("nested errors cannot resume"),
            };
        }
        Ok(result)
    }
    pub(super) fn typed_keep<const RECORD: bool>(&mut self, index: usize) -> Exec<Value> {
        let ty = self.program.keeps[index].ty.clone();
        let body = self.keep_bodies[index].clone();
        let mut slots = vec![None; body.slots.len()];
        let result = match self.typed_expr::<RECORD>(&body, body.value.expect("sealed keep root"), &mut slots)
        {
            Err(Failure::Abort(error)) if matches!(ty, Type::Result(..)) => {
                Value::Result(false, Box::new(error))
            }
            result => result?,
        };
        Ok(self.coerce(result, &ty)?)
    }
    fn typed_block<const RECORD: bool>(
        &mut self,
        body: &Body,
        instructions: &[Instruction],
        slots: &mut Frame,
    ) -> Exec<Option<Value>> {
        for instruction in instructions {
            self.tick()?;
            match instruction {
                Instruction::Let { slot, value, .. } => {
                    let value = self.typed_expr::<RECORD>(body, *value, slots)?;
                    slots[*slot] = Some(self.coerce(value, &body.slots[*slot].ty)?);
                }
                Instruction::Return(value) => {
                    return Ok(Some(self.typed_expr::<RECORD>(body, *value, slots)?))
                }
                Instruction::Eval(value) => {
                    self.typed_expr::<RECORD>(body, *value, slots)?;
                }
                Instruction::Emit { channel, value } => {
                    let value = self.typed_expr::<RECORD>(body, *value, slots)?;
                    let value = self.coerce(value, &self.program.events[channel])?;
                    self.staged.push((channel.clone(), value));
                }
                Instruction::If {
                    condition,
                    on_true,
                    on_false,
                } => {
                    let value = self.typed_expr::<RECORD>(body, *condition, slots)?;
                    let Value::Bool(value) = value else {
                        return Err("if requires Bool".into());
                    };
                    if let Some(value) =
                        self.typed_block::<RECORD>(body, if value { on_true } else { on_false }, slots)?
                    {
                        return Ok(Some(value));
                    }
                }
            }
        }
        Ok(None)
    }
    fn typed_args<const RECORD: bool>(
        &mut self,
        body: &Body,
        arguments: &[NodeId],
        slots: &mut Frame,
    ) -> Exec<Vec<Value>> {
        arguments
            .iter()
            .map(|&id| self.typed_expr::<RECORD>(body, id, slots))
            .collect()
    }
    fn typed_apply<const RECORD: bool>(
        &mut self,
        body: &Body,
        parameter: SlotId,
        value: NodeId,
        slots: &mut Frame,
        argument: Value,
    ) -> Exec<Value> {
        let previous = slots[parameter].replace(argument);
        let result = self.typed_expr::<RECORD>(body, value, slots);
        // A callback frame must be restored even on a local or host exit.
        slots[parameter] = previous;
        result
    }
    #[inline(always)]
    fn typed_expr<const RECORD: bool>(&mut self, body: &Body, id: NodeId, slots: &mut Frame) -> Exec<Value> {
        #[cfg(not(target_arch="wasm32"))]
        if RECORD {
            return trace::typed(&body.nodes[id], || self.typed_expr_impl::<RECORD>(body, id, slots));
        }
        self.typed_expr_impl::<RECORD>(body, id, slots)
    }
    fn typed_expr_impl<const RECORD: bool>(&mut self, body: &Body, id: NodeId, slots: &mut Frame) -> Exec<Value> {
        self.tick()?;
        let node = &body.nodes[id];
        let ty = match &node.ty {
            ExprType::Value(t) => t,
            ExprType::Lambda { .. } => return Err("lambda cannot execute alone".into()),
        };
        match &node.kind {
            Kind::Number(n) => Ok(match ty {
                Type::U32 => Value::U32((*n).try_into().map_err(|_| "u32 literal out of range")?),
                Type::Int => Value::Int(BigInt::from(*n)),
                Type::I32 => Value::I32(*n as i32),
                Type::F32 => Value::F32((*n as f32).to_bits()),
                Type::F64 => Value::F64((*n as f64).to_bits()),
                _ => Value::U64(*n),
            }),
            Kind::Bool(v) => Ok(Value::Bool(*v)),
            Kind::Float(bits) => Ok(Value::F32(*bits)),
            Kind::Double(bits) => Ok(Value::F64(*bits)),
            Kind::Neg { value } => Ok(match self.typed_expr::<RECORD>(body, *value, slots)? {
                Value::I32(v) => Value::I32(v.wrapping_neg()),
                Value::U32(v) => Value::U32(v.wrapping_neg()),
                Value::U64(v) => Value::U64(v.wrapping_neg()),
                Value::F32(v) => Value::F32(v ^ 0x80000000),
                Value::F64(v) => Value::F64(v ^ 0x8000000000000000),
                Value::Int(v) => Value::Int(-v),
                _ => return Err("numeric negation".into()),
            }),
            Kind::VectorField {
                receiver,
                component,
            } => {
                let Value::Vector(xs) = self.typed_expr::<RECORD>(body, *receiver, slots)? else {
                    return Err("vector component".into());
                };
                xs.get(*component)
                    .cloned()
                    .ok_or_else(|| Failure::Host("vector dimension mismatch".into()))
            }
            Kind::String(v) => Ok(Value::String(v.clone())),
            Kind::Unit => Ok(Value::Unit),
            Kind::None => Ok(Value::Option(None)),
            Kind::Local(slot) => slots[*slot]
                .clone()
                .ok_or_else(|| Failure::Host("uninitialised checked slot".into())),
            Kind::State(_) => Err("table roots are accessed through table operations".into()),
            Kind::Keep(index) => self.typed_keep::<RECORD>(*index),
            Kind::Enum { name, variant } => Ok(Value::Enum(
                name.clone(),
                self.program.enums[name][*variant].clone(),
            )),
            Kind::Record { name, fields } => {
                let schema = self.program.records[name].clone();
                let mut out = BTreeMap::new();
                for (field, value) in fields {
                    let value = self.typed_expr::<RECORD>(body, *value, slots)?;
                    let (name, ty) = &schema[*field];
                    out.insert(name.clone(), self.coerce(value, ty)?);
                }
                Ok(Value::Record(name.clone(), out))
            }
            Kind::Field {
                record,
                receiver,
                field,
            } => {
                let value = self.typed_expr::<RECORD>(body, *receiver, slots)?;
                let Value::Record(_, mut fields) = value else {
                    return Err("field requires record".into());
                };
                fields
                    .remove(&self.program.records[record][*field].0)
                    .ok_or_else(|| Failure::Host("unknown field".into()))
            }
            Kind::Binary { op, left, right } => {
                let left = self.typed_expr::<RECORD>(body, *left, slots)?;
                let right = self.typed_expr::<RECORD>(body, *right, slots)?;
                Self::binary(op, left, right)
            }
            Kind::And { left, right } | Kind::Or { left, right } => {
                let left = self.typed_expr::<RECORD>(body, *left, slots)?;
                let lazy = matches!(node.kind, Kind::And { .. });
                match left {
                    Value::Bool(v) if v != lazy => Ok(Value::Bool(v)),
                    Value::Bool(_) => self.typed_expr::<RECORD>(body, *right, slots),
                    _ => Err("Bool operand required".into()),
                }
            }
            Kind::Try { value } => match self.typed_expr::<RECORD>(body, *value, slots)? {
                Value::Result(true, value) => Ok(*value),
                Value::Result(false, error) => Err(Failure::Abort(*error)),
                _ => Err("? requires Result".into()),
            },
            Kind::Builtin { name, arguments } => {
                if name == "choose" {
                    let Value::Bool(condition) = self.typed_expr::<RECORD>(body, arguments[0], slots)? else {
                        return Err("choose condition".into());
                    };
                    return self.typed_expr::<RECORD>(body, arguments[if condition { 1 } else { 2 }], slots);
                }
                let args = self.typed_args::<RECORD>(body, arguments, slots)?;
                self.builtin(name, args, ty)
            }
            Kind::PureCall {
                function,
                arguments,
            } => {
                let args = self.typed_args::<RECORD>(body, arguments, slots)?;
                self.pure_call::<RECORD>(*function, args)
            }
            Kind::QueryCall { action, arguments } | Kind::ChangeCall { action, arguments } => {
                let args = self.typed_args::<RECORD>(body, arguments, slots)?;
                self.typed_action::<RECORD>(*action, args, true)
            }
            Kind::Table {
                root,
                method,
                arguments,
            } => {
                let name = self.program.states[*root].name.clone();
                if method=="shared_keys" {
                    let Kind::State(other)=body.nodes[arguments[0]].kind else{return Err("shared_keys root".into());};
                    let other=&self.tables[&self.program.states[other].name];
                    return Ok(Value::List(self.tables[&name].keys().filter(|k|other.contains_key(*k)).cloned().collect()));
                }
                if method=="sum_by" || method=="count_where" {
                    let Kind::Lambda {parameter,body: callback}=body.nodes[arguments[0]].kind else {return Err("scan callback".into());};
                    let values=self.tables[&name].values().cloned().collect::<Vec<_>>();
                    let ExprType::Value(result_type)=&node.ty else {unreachable!()};
                    let mut result=match result_type {Type::U64=>Value::U64(0),Type::U32=>Value::U32(0),Type::I32=>Value::I32(0),Type::F32=>Value::F32(0),Type::F64=>Value::F64(0),Type::Int=>Value::Int(0.into()),_=>return Err("scan result type".into())};
                    for value in values {
                        let contribution=self.typed_apply::<RECORD>(body,parameter,callback,slots,value)?;
                        if method=="count_where" {if contribution==Value::Bool(true) {let Value::Int(n)=&mut result else {unreachable!()};*n+=1;}else if contribution!=Value::Bool(false){return Err("scan predicate".into());}}
                        else {result=Self::binary("+",result,contribution)?;}
                    }
                    return Ok(result);
                }
                let args = self.typed_args::<RECORD>(body, arguments, slots)?;
                self.table(&name, method, args)
            }
            Kind::Method {
                receiver,
                method,
                arguments,
            } => {
                let receiver = self.typed_expr::<RECORD>(body, *receiver, slots)?;
                if method == "at_or" {
                    let Value::List(values)=receiver else{return Err("at_or list receiver".into());};
                    let Value::U32(index)=self.typed_expr::<RECORD>(body,arguments[0],slots)? else{return Err("at_or u32 index".into());};
                    // The fallback is eager even when the index is present.
                    let fallback=self.typed_expr::<RECORD>(body,arguments[1],slots)?;
                    return Ok(values.get(index as usize).cloned().unwrap_or(fallback));
                }
                if method == "concat" {
                    let Value::List(mut left) = receiver else { return Err("concat list receiver".into()); };
                    let Value::List(right) = self.typed_expr::<RECORD>(body, arguments[0], slots)? else { return Err("concat list argument".into()); };
                    left.extend(right);
                    return Ok(Value::List(left));
                }
                if method == "fold" {
                    let (branch, input) = match receiver {
                        Value::Option(Some(v)) => (0, *v),
                        Value::Option(None) => (1, Value::Unit),
                        Value::Result(ok, v) => (if ok { 0 } else { 1 }, *v),
                        _ => return Err("fold receiver".into()),
                    };
                    let Kind::Lambda {
                        parameter,
                        body: value,
                    } = body.nodes[arguments[branch]].kind
                    else {
                        return Err("fold branch".into());
                    };
                    return self.typed_apply::<RECORD>(body, parameter, value, slots, input);
                }
                if method == "unwrap_or" {
                    let fallback = self.typed_expr::<RECORD>(body, arguments[0], slots)?;
                    return match receiver {
                        Value::Option(Some(v)) => Ok(*v),
                        Value::Option(None) => Ok(fallback),
                        _ => Err("unwrap_or requires Option".into()),
                    };
                }
                if method == "ok_or" {
                    // Deliberately eager: fallback evaluation is observable.
                    let fallback = self.typed_expr::<RECORD>(body, arguments[0], slots)?;
                    return match receiver {
                        Value::Option(Some(v)) => Ok(Value::Result(true, v)),
                        Value::Option(None) => Ok(Value::Result(false, Box::new(fallback))),
                        _ => Err("ok_or requires Option".into()),
                    };
                }
                let Kind::Lambda {
                    parameter,
                    body: value,
                } = body.nodes[arguments[0]].kind
                else {
                    return Err("method requires lambda".into());
                };
                match receiver {
                    Value::List(xs) => {
                        let mut out = Vec::with_capacity(xs.len());
                        for x in xs {
                            let mapped =
                                self.typed_apply::<RECORD>(body, parameter, value, slots, x.clone())?;
                            if method == "map" {
                                out.push(mapped);
                            } else if mapped == Value::Bool(true) {
                                out.push(x);
                            } else if mapped != Value::Bool(false) {
                                return Err("filter requires Bool".into());
                            }
                        }
                        Ok(Value::List(out))
                    }
                    Value::Option(v) => Ok(Value::Option(match v {
                        Some(v) => Some(Box::new(
                            self.typed_apply::<RECORD>(body, parameter, value, slots, *v)?,
                        )),
                        None => None,
                    })),
                    Value::Result(ok, v) => {
                        let map = (ok && method == "map") || (!ok && method == "map_err");
                        Ok(Value::Result(
                            ok,
                            if map {
                                Box::new(self.typed_apply::<RECORD>(body, parameter, value, slots, *v)?)
                            } else {
                                v
                            },
                        ))
                    }
                    _ => Err("unsupported receiver".into()),
                }
            }
            Kind::Bind {
                slot,
                value,
                body: expression,
                ..
            } => {
                let value = self.typed_expr::<RECORD>(body, *value, slots)?;
                self.typed_apply::<RECORD>(body, *slot, *expression, slots, value)
            }
            Kind::Lambda { .. } => Err("lambda cannot execute alone".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_core_executes_resolved_callback_scopes_without_knowledge_or_lowerings() {
        let p = crate::syntax::parse(
            r#"module slots;
            query scopes(seed:u32, take:Bool)->Option<u32> {
                let kept=Some(seed);
                if take {let branch:u32=3; branch;} else {let branch:u32=4; branch;}
                return kept.map(fn(seed)=>seed+1).map(fn(x)=>x+seed);
            }"#,
        )
        .unwrap();
        let mut rt = Runtime::new(p).unwrap();
        let ir = rt.action_ir().bytes().unwrap();
        let before = rt.checkpoint_portable().unwrap();
        for take in [false, true] {
            for (seed, want) in [(5, 11), (u32::MAX, u32::MAX)] {
                let out = rt
                    .invoke("scopes", vec![Value::U32(seed), Value::Bool(take)])
                    .unwrap();
                assert_eq!(out.result, Value::Option(Some(Box::new(Value::U32(want)))));
                assert!(!out.committed);
                assert_eq!(rt.checkpoint_portable().unwrap(), before);
                assert_eq!(rt.action_ir().bytes().unwrap(), ir);
            }
        }
    }
    #[test]
    fn table_resources_are_rejected_as_values_by_the_independent_core() {
        let prefix = "module roots; state Rows:Table<u32,u32> = Table.empty(); ";
        for expression in [
            "query bad()->Unit reads(Rows){Rows; return ();}",
            "query bad()->Table<u32,u32> reads(Rows){return Rows;}",
            "keep bad:Option<Table<u32,u32>> = None;",
        ] {
            let p = crate::syntax::parse(&format!("{prefix}{expression}")).unwrap();
            assert!(crate::core::CheckedModule::from_source(p).is_err());
        }
        let p = crate::syntax::parse(&format!(
            "{prefix} query values()->List<u32> reads(Rows){{return Rows.values();}}"
        ))
        .unwrap();
        let mut rt = Runtime::new(p).unwrap();
        assert_eq!(
            rt.invoke("values", vec![]).unwrap().result,
            Value::List(vec![])
        );
    }
}
