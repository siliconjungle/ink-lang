//! Trusted graphics may provide a faster fragment for a prepared draw.
//! The author supplies both implementations. Only the input predicate is
//! lowered here. It is a bounded conjunction of literal comparisons.
use super::super::schema::{Expansion, FragmentVariant, Pass, Resource, WordTest};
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

fn test(
    module: &naga::Module,
    f: &Function,
    id: Expr,
    pass: &Pass,
    expansions: &[Expansion],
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
    if input.resource == Resource::FloatTexture
        || expansions.iter().any(|e| e.source == input.source)
    {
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
            _ => tests.push(test(module, f, value, pass, expansions)?),
        }
    }
    Some(tests)
}

pub(super) fn fragment(
    shader: &Program,
    pass: &Pass,
    original: usize,
    vertex: usize,
    expansions: &[Expansion],
) -> LangResult<Option<FragmentVariant>> {
    let module = &shader.module;
    let before = &module.entry_points[original];
    let name = format!("fast_{}", before.name);
    let guard = format!("when_{name}");
    let enabled = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(&guard));
    let alternate = super::find(shader, &name, ShaderStage::Fragment);
    let (i, condition) = match (alternate, enabled) {
        (None, None) => return Ok(None),
        (Some(i), Some((_, f))) => (i, f),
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
    let tests = tests(module, condition, pass, expansions).ok_or_else(|| {
        format!("{guard} requires fixed comparisons of uploaded words with u32 or f32 literals, joined with &")
    })?;
    Ok(Some(FragmentVariant {
        entry: name,
        tests,
        inputs: inputs.into_iter().collect(),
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
