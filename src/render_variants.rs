//! Trusted graphics may provide a faster fragment for a prepared draw.
//! The author supplies both implementations. Only the input predicate is
//! lowered here. It is a bounded conjunction of literal comparisons.
use super::super::schema::{Expansion, FragmentSpan, FragmentVariant, Pass, WordTest};
use crate::{graphics::Program, LangResult};
use naga::{
    BinaryOperator as Op, Expression as E, Function, Handle, Literal, ShaderStage, Statement,
    TypeInner,
};
use std::collections::BTreeSet;

type Expr = Handle<E>;

/// Follow constant field, array and vector selectors. Use the shader's
/// layout, including struct padding and array stride, rather than the
/// declaration order or offsets supplied by the application.
fn address(module: &naga::Module, f: &Function, mut pointer: Expr) -> Option<(u32, u32)> {
    let mut path = Vec::new();
    while let E::AccessIndex { base, index } = f.expressions[pointer] {
        if path.len() == 8 {
            return None;
        }
        path.push(index);
        pointer = base;
    }
    let E::GlobalVariable(handle) = f.expressions[pointer] else {
        return None;
    };
    let global = &module.global_variables[handle];
    if !matches!(global.space, naga::AddressSpace::Uniform)
        && !matches!(global.space, naga::AddressSpace::Storage { access } if access == naga::StorageAccess::LOAD)
    {
        return None;
    }
    let binding = global.binding.as_ref()?;
    if binding.group != 0 {
        return None;
    }
    let mut ty = global.ty;
    let mut byte = 0u32;
    for (n, &index) in path.iter().rev().enumerate() {
        match &module.types[ty].inner {
            TypeInner::Struct { members, .. } => {
                let member = members.get(index as usize)?;
                byte = byte.checked_add(member.offset)?;
                ty = member.ty;
            }
            TypeInner::Array { base, stride, .. } => {
                byte = byte.checked_add(index.checked_mul(*stride)?)?;
                ty = *base;
            }
            TypeInner::Vector { scalar, .. } if n + 1 == path.len() && scalar.width == 4 => {
                byte = byte.checked_add(index.checked_mul(4)?)?;
                return (byte % 4 == 0).then_some((binding.binding, byte / 4));
            }
            _ => return None,
        }
    }
    match module.types[ty].inner {
        TypeInner::Scalar(s) if s.width == 4 && byte % 4 == 0 => Some((binding.binding, byte / 4)),
        _ => None,
    }
}

// Only accept a direct word per instance, optionally after a fixed header.
// Never run user shader code on the host to choose a pipeline.
fn span_address(module: &naga::Module, f: &Function, pointer: Expr) -> Option<(u32, u32)> {
    let code = &f.expressions;
    let E::Access { base, index } = code[pointer] else {
        return None;
    };
    let E::GlobalVariable(global) = code[base] else {
        return None;
    };
    let input = &module.global_variables[global];
    let binding = input.binding.as_ref()?;
    if binding.group != 0
        || !matches!(input.space, naga::AddressSpace::Storage { access } if access == naga::StorageAccess::LOAD)
    {
        return None;
    }
    let TypeInner::Array {
        base,
        size: naga::ArraySize::Dynamic,
        stride: 4,
    } = module.types[input.ty].inner
    else {
        return None;
    };
    if !matches!(
        module.types[base].inner,
        TypeInner::Scalar(naga::Scalar::U32)
    ) {
        return None;
    }
    let offset = match code[index] {
        E::FunctionArgument(0) => 0,
        E::Binary {
            op: Op::Add,
            left,
            right,
        } => match (&code[left], &code[right]) {
            (E::Literal(Literal::U32(n)), E::FunctionArgument(0))
            | (E::FunctionArgument(0), E::Literal(Literal::U32(n))) => *n,
            _ => return None,
        },
        _ => return None,
    };
    Some((binding.binding, offset))
}

fn span_test(
    module: &naga::Module,
    f: &Function,
    pass: &Pass,
    expansions: &[Expansion],
) -> Option<WordTest> {
    let [arg] = f.arguments.as_slice() else {
        return None;
    };
    if !matches!(
        module.types[arg.ty].inner,
        TypeInner::Scalar(naga::Scalar::U32)
    ) || !f.local_variables.is_empty()
    {
        return None;
    }
    let (Statement::Return { value: Some(id) }, prefix) = f.body.split_last()? else {
        return None;
    };
    if !prefix.iter().all(|s| matches!(s, Statement::Emit(_))) {
        return None;
    }
    test(module, f, *id, pass, expansions, span_address)
}

fn test(
    module: &naga::Module,
    f: &Function,
    id: Expr,
    pass: &Pass,
    expansions: &[Expansion],
    address: fn(&naga::Module, &Function, Expr) -> Option<(u32, u32)>,
) -> Option<WordTest> {
    let code = &f.expressions;
    let E::Binary {
        op: Op::Equal,
        left,
        right,
    } = code[id]
    else {
        return None;
    };
    let expected = match code[right] {
        E::Literal(Literal::U32(value)) => value,
        // Compare exact bits. Signed zero can miss an optimisation but
        // cannot cause selection when float equality would be false.
        E::Literal(Literal::F32(value)) if value.is_finite() => value.to_bits(),
        _ => return None,
    };
    let (value, mask) = match code[left] {
        E::Binary {
            op: Op::And,
            left,
            right,
        } => {
            let E::Literal(Literal::U32(mask)) = code[right] else {
                return None;
            };
            (left, mask)
        }
        _ => (left, u32::MAX),
    };
    let E::Load { pointer } = code[value] else {
        return None;
    };
    let (slot, word) = address(module, f, pointer)?;
    let input = pass.bindings.iter().find(|b| b.slot == slot)?;
    if input.resource.is_texture() || expansions.iter().any(|e| e.source == input.source) {
        return None;
    }
    Some(WordTest {
        source: input.source.clone(),
        word,
        mask,
        expected,
    })
}

fn tests(
    module: &naga::Module,
    f: &Function,
    pass: &Pass,
    expansions: &[Expansion],
) -> Option<Vec<WordTest>> {
    if !f.arguments.is_empty() || !f.local_variables.is_empty() {
        return None;
    }
    let (last, prefix) = f.body.split_last()?;
    if !prefix.iter().all(|v| matches!(v, Statement::Emit(_))) {
        return None;
    }
    let Statement::Return { value: Some(value) } = last else {
        return None;
    };
    let mut pending = vec![*value];
    let mut tests = Vec::new();
    while let Some(value) = pending.pop() {
        if tests.len() + pending.len() >= 8 {
            return None;
        }
        match f.expressions[value] {
            // Eager boolean '&' has no control flow, unlike short-circuit '&&'.
            E::Binary {
                op: Op::And,
                left,
                right,
            } => {
                pending.push(right);
                pending.push(left);
            }
            _ => tests.push(test(module, f, value, pass, expansions, address)?),
        }
    }
    Some(tests)
}

fn pair(
    shader: &Program,
    pass: &Pass,
    original: usize,
    vertex: usize,
    prefix: &str,
) -> LangResult<Option<(String, Handle<Function>, Vec<u32>)>> {
    let module = &shader.module;
    let before = &module.entry_points[original];
    let name = format!("{prefix}_{}", before.name);
    let guard = format!("when_{name}");
    let enabled = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(&guard));
    let alternate = super::find(shader, &name, ShaderStage::Fragment);
    let (i, condition) = match (alternate, enabled) {
        (None, None) => return Ok(None),
        (Some(i), Some((handle, _))) => (i, handle),
        _ => return Err(format!("{name} and {guard} must be supplied together")),
    };
    let after = &module.entry_points[i].function;
    let output = |f: &Function| f.result.as_ref().map(|r| (r.ty, r.binding.clone()));
    let input = |arg: &naga::FunctionArgument| (arg.ty, arg.binding.clone());
    if output(after) != output(&before.function)
        || !after
            .arguments
            .iter()
            .map(input)
            .eq(before.function.arguments.iter().map(input))
    {
        return Err(format!(
            "{name} must preserve the fragment interface of {}",
            before.name
        ));
    }
    let active =
        |i: usize, h: Handle<naga::GlobalVariable>| !shader.info.get_entry_point(i)[h].is_empty();
    let mut inputs = BTreeSet::new();
    for (h, v) in module.global_variables.iter() {
        let Some(b) = &v.binding else {
            continue;
        };
        let declared = pass.bindings.iter().any(|input| input.slot == b.binding);
        if active(i, h) && !active(original, h) {
            return Err(format!("{name} adds a fragment resource"));
        }
        if !declared && active(original, h) && !active(i, h) {
            return Err(format!("{name} must retain the prepared fragment table"));
        }
        if declared && (active(vertex, h) || active(i, h)) {
            inputs.insert(b.binding);
        }
    }
    Ok(Some((name, condition, inputs.into_iter().collect())))
}

pub(super) fn fragment(
    shader: &Program,
    pass: &Pass,
    original: usize,
    vertex: usize,
    expansions: &[Expansion],
    indexed: bool,
) -> LangResult<Option<FragmentVariant>> {
    let module = &shader.module;
    let fast = pair(shader, pass, original, vertex, "fast")?;
    let specialized = pair(shader, pass, original, vertex, "span")?;
    if specialized.is_some() && (!indexed || fast.is_none()) {
        return Err("span fragments require an indexed draw and a fast fragment".into());
    }
    let Some((entry, condition, inputs)) = fast else {
        return Ok(None);
    };
    let tests = tests(module, &module.functions[condition], pass, expansions).ok_or_else(|| {
        format!("when_{entry} requires fixed comparisons of uploaded words with u32 or f32 literals, joined with &")
    })?;
    let span = if let Some((entry, condition, _)) = specialized {
        let test = span_test(module, &module.functions[condition], pass, expansions).ok_or_else(|| {
            format!("when_{entry} requires one u32 instance parameter and a masked or plain comparison on a read-only word array indexed by that instance plus a constant")
        })?;
        Some(FragmentSpan { entry, test })
    } else {
        None
    };
    Ok(Some(FragmentVariant {
        entry,
        tests,
        inputs,
        span,
    }))
}

#[cfg(test)]
mod checks {
    use super::*;

    fn plan(guard: &str, expanded: bool) -> Option<FragmentVariant> {
        let code = format!(
            r#"
            struct View {{ scale:f32, panes:vec4<f32> }}
            @group(0) @binding(0) var<uniform> view:View;
            @group(0) @binding(3) var<storage,read> rows:array<vec2<u32>>;
            @group(0) @binding(4) var<storage,read> unused:array<u32>;
            fn when_fast_draw()->bool {{ return {guard}; }}
        "#
        );
        let module = naga::front::wgsl::parse_str(&code).unwrap();
        let pass:Pass=serde_json::from_value(serde_json::json!({
            "vertex":"v","fragment":"draw","blend":false,"topology":"Triangles",
            "attachments":[],"draw":{"vertices":3,"instances":1},
            "bindings":[
                {"slot":0,"source":"view","resource":"Uniform","vertex":true,"fragment":false},
                {"slot":3,"source":"data","resource":"ReadOnlyStorage","vertex":false,"fragment":true}
            ]
        })).unwrap();
        let expansions = if expanded {
            vec![Expansion {
                kernel: "expand".into(),
                source: "data".into(),
                capacity: 4,
                stride: 4,
                workgroup: 4,
                write: 11,
                inputs: vec![],
            }]
        } else {
            vec![]
        };
        let (_, f) = module.functions.iter().next().unwrap();
        let tests = tests(&module, f, &pass, &expansions)?;
        Some(FragmentVariant {
            entry: "fast_draw".into(),
            span: None,
            tests,
            inputs: vec![],
        })
    }

    #[test]
    fn predicate_tracks_current_words_with_real_shader_layout() {
        let variant = plan("(view.panes.y==1.0) & ((rows[2].x & 15u)==4u)", false).unwrap();
        let matches = |pane: f32, last: u32| {
            variant.matches(|name, i| match (name, i) {
                ("view", 5) => Some(pane.to_bits()),
                ("data", 4) => Some(last),
                _ => None,
            })
        };
        assert!(matches(1.0, 0x74));
        assert!(!matches(2.0, 0x74));
        assert!(!matches(1.0, 0x75));
        assert!(!variant.matches(|_, _| None));
        assert!(matches(1.0, 0x84));
    }

    #[test]
    fn span_runs_preserve_order_and_fall_back_on_missing_words() {
        let mut span = FragmentSpan {
            entry: "span_draw".into(),
            test: WordTest {
                source: "data".into(),
                word: 2,
                mask: 8,
                expected: 8,
            },
        };
        let rows = [8, 8, 0, 0, 9, 11, 1, 8];
        let runs = |s: &FragmentSpan, n| s.runs(n, |_, i| rows.get(i).copied()).collect::<Vec<_>>();
        assert!(runs(&span, 0).is_empty());
        assert_eq!(
            runs(&span, 8),
            [
                (0..2, false),
                (2..4, true),
                (4..5, false),
                (5..6, true),
                (6..8, false)
            ]
        );
        span.test.word = u32::MAX;
        assert_eq!(runs(&span, 4), [(0..4, false)]);
    }

    #[test]
    fn reject_conditions_the_host_cannot_reproduce() {
        for condition in [
            "view.scale>1.0",
            "rows[rows[0].x].x==2u",
            "unused[0]==1u",
            "(view.panes.y==1.0) && (rows[2].x==4u)",
            &["(rows[1].y==0u)"; 9].join(" & "),
        ] {
            assert!(plan(condition, false).is_none(), "{condition}");
        }
        assert!(plan("rows[2].x==4u", true).is_none());
    }
}
