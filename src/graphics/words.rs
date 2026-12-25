//! For WebGL2, a checked read-only runtime array of u32 becomes a red integer
//! texture. Texel zero stores the exact logical length, excluding row padding.
//! Reject arbitrary pointer expressions, aliases and resource shadowing rather
//! than accepting GLSL ES storage buffers that the platform cannot bind.
use super::*;
use naga::{AddressSpace, ArraySize, Scalar, StorageAccess, TypeInner};

pub(super) fn for_gl(original: &Program) -> LangResult<Option<Program>> {
    let mut globals = BTreeSet::new();
    for (_, g) in original.module.global_variables.iter() {
        if let AddressSpace::Storage { access } = g.space {
            if access != StorageAccess::LOAD {
                return Err("WebGL2 does not support writable storage".into());
            }
            let TypeInner::Array {
                base,
                size: ArraySize::Dynamic,
                stride: 4,
            } = original.module.types[g.ty].inner
            else {
                return Err("WebGL2 storage requires a read-only array<u32>".into());
            };
            if original.module.types[base].inner != TypeInner::Scalar(Scalar::U32) {
                return Err("WebGL2 storage requires u32 words".into());
            }
            globals.insert(g.name.as_deref().ok_or("unnamed storage global")?);
        }
    }
    let text = &original.wgsl;
    // GLSL ES 3.00 has only the 2x16 forms. Do this after checking the
    // original program so WebGPU, Metal and SPIR-V keep the native forms.
    let builtin = |key: &str| {
        text.contains(key)
            && !original
                .module
                .functions
                .iter()
                .any(|(_, f)| f.name.as_deref() == Some(key))
    };
    let pack = builtin("pack4x8unorm");
    let unpack = builtin("unpack4x8unorm");
    if globals.is_empty() && !pack && !unpack {
        return Ok(None);
    }
    let ts = tokens(text, 8_000_000)?;
    let mut edits = BTreeMap::new();
    let mut declared = BTreeSet::new();
    let mut functions = String::new();
    let mut use_pack = false;
    let mut use_unpack = false;
    let mut unmatched = vec![];
    let mut close = BTreeMap::new();
    for (i, t) in ts.iter().enumerate() {
        if t.text.starts_with("inkTexel_") {
            return Err("reserved WebGL2 word helper name".into());
        }
        if t.text == "[" {
            unmatched.push(i)
        } else if t.text == "]" {
            close.insert(unmatched.pop().ok_or("unbalanced word index")?, i);
        }
    }
    for (i, t) in ts.iter().enumerate() {
        let key = t.text.as_str();
        if i > 0 && ts[i - 1].text == "." {
            continue;
        }
        if name(&ts, i + 1) == "(" {
            if pack && key == "pack4x8unorm" {
                edits.insert(t.start, (t.end, "inkTexel_pack4".to_owned()));
                use_pack = true;
                continue;
            }
            if unpack && key == "unpack4x8unorm" {
                edits.insert(t.start, (t.end, "inkTexel_unpack4".to_owned()));
                use_unpack = true;
                continue;
            }
        }
        if !globals.contains(key) {
            continue;
        }
        if i >= 6
            && ["var", "<", "storage", ",", "read", ">"]
                .iter()
                .enumerate()
                .all(|(j, k)| name(&ts, i - 6 + j) == *k)
            || i >= 4
                && ["var", "<", "storage", ">"]
                    .iter()
                    .enumerate()
                    .all(|(j, k)| name(&ts, i - 4 + j) == *k)
        {
            if !declared.insert(key) {
                return Err("duplicate WebGL2 storage declaration".into());
            }
            let start = if ts[i - 2].text == "read" {
                i - 6
            } else {
                i - 4
            };
            let end = ts[i + 1..]
                .iter()
                .position(|t| t.text == ";")
                .ok_or("incomplete word storage declaration")?
                + i
                + 1;
            edits.insert(
                ts[start].start,
                (ts[end].end, format!("var {key}:texture_2d<u32>;")),
            );
            functions.push_str(&format!(
                r#"
fn inkTexel_length_{key}()->u32{{return textureLoad({key},vec2<i32>(0,0),0).x;}}
fn inkTexel_read_{key}(i:u32)->u32{{
    if i>=inkTexel_length_{key}(){{return 0u;}}
    let w=textureDimensions({key}).x;
    let address=i+1u;
    return textureLoad({key},vec2<i32>(i32(address%w),i32(address/w)),0).x;
}}
"#
            ));
        } else if i >= 3
            && name(&ts, i - 3) == "arrayLength"
            && name(&ts, i - 2) == "("
            && name(&ts, i - 1) == "&"
            && name(&ts, i + 1) == ")"
        {
            edits.insert(
                ts[i - 3].start,
                (ts[i + 1].end, format!("inkTexel_length_{key}()")),
            );
        } else if name(&ts, i + 1) == "[" {
            let end = *close.get(&(i + 1)).ok_or("unclosed word access")?;
            edits.insert(
                t.start,
                (ts[i + 1].end, format!("inkTexel_read_{key}(u32(")),
            );
            edits.insert(ts[end].start, (ts[end].end, "))".to_owned()));
        } else {
            return Err(format!(
                "unsupported WebGL2 use of {key}, use direct indexing or arrayLength(&{key})"
            ));
        }
    }
    // Evaluate arguments once, in the same lane order as WGSL.
    if use_pack {
        functions.push_str(
            r#"
fn inkTexel_pack4(value:vec4<f32>)->u32{
    let v=clamp(value,vec4<f32>(0.0),vec4<f32>(1.0));
    let b=vec4<u32>(floor(v*255.0+vec4<f32>(0.5)));
    return b.x|(b.y<<8u)|(b.z<<16u)|(b.w<<24u);
}
"#,
        );
    }
    if use_unpack {
        functions.push_str(
            r#"
fn inkTexel_unpack4(word:u32)->vec4<f32>{
    let lanes=vec4<u32>(word,word>>8u,word>>16u,word>>24u)&vec4<u32>(255u);
    return vec4<f32>(lanes)/255.0;
}
"#,
        );
    }
    if declared != globals {
        return Err("missing WebGL2 storage declaration".into());
    }
    let mut wgsl = String::new();
    let mut cursor = 0;
    for (i, (end, replacement)) in edits {
        if i < cursor {
            return Err("overlapping storage declarations".into());
        }
        wgsl.push_str(&text[cursor..i]);
        wgsl.push_str(&replacement);
        cursor = end;
    }
    wgsl.push_str(&text[cursor..]);
    wgsl.push_str(&functions);
    validate(wgsl, original.origins.clone()).map(Some)
}
