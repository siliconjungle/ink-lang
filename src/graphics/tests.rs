use super::*;

#[test]
fn ink_locals_can_use_future_wgsl_keywords_without_capturing_identifiers() {
    let source = r#"graphics {
        const inkLocal_move_0:f32 = 0.25;
        fn helper(active:f32)->f32 {
            // let move=active; retain this comment
            let move=active+inkLocal_move_0;
            var class=move;
            class=class+move;
            return class;
        }
        @fragment fn mover()->@location(0) Vec4<f32>{
            return Vec4<f32>(helper(0.25));
        }
    }"#;
    let regions = [0..source.len()];
    let shader = compile(std::iter::once(Unit {
        path: Path::new("example.ink"), module: "Example",
        source, regions: &regions, aliases: BTreeMap::new(),
    })).unwrap().unwrap().wgsl;
    assert!(shader.contains("let inkLocal_move_1=inkLocal_active_0+inkLocal_move_0;"));
    assert!(shader.contains("var inkLocal_class_0=inkLocal_move_1;"));
    assert!(shader.contains("// let move=active; retain this comment"));
    assert!(shader.contains("fn mover()"));
    assert_eq!(shader.lines().count(), source.lines().count());
}

const RASTER: &str = r#"
struct Scene { tint: vec4<f32>, }
const LAST: u32 = 2u;
const WEIGHT: f32 = 0.123456791;
alias Word = u32;
@group(0) @binding(1) var<storage,read> pixels: array<Word>;
@group(0) @binding(3) var<uniform> scene: Scene;
fn fetch_word(i:u32) -> u32 { return pixels[min(i,LAST)]; }
fn channel(i:u32) -> f32 { return f32(fetch_word(i) & 255u)*WEIGHT; }
@vertex fn original(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(channel(i),0.0,0.0,1.0);
}
@fragment fn paint() -> @location(0) vec4<f32> {
    return scene.tint*unpack4x8unorm(fetch_word(0u));
}
"#;

const PREPARATION: &str = r#"
// Unselected helpers may use the same input with a nonportable pointer.
/* The WGSL lexer allows /* multiple levels */ } var scratch; inkTexel_ignored */
@group(0) @binding(7) var<storage,read_write> scratch: array<u32>;
@group(0) @binding(8) var<storage,read> pairs: array<vec2<u32>>;
fn fill_cell(i:u32) {
    let source_word = &pixels[i];
    scratch[i] = *source_word + pairs[i].x;
}
@compute
@workgroup_size(1)
fn prepare(@builtin(global_invocation_id) id:vec3<u32>) {
    if id.x < arrayLength(&scratch) { fill_cell(id.x); }
}
fn prepared_value() -> u32 { return scratch[0u]; }
@fragment fn prepared() -> @location(0) vec4<f32> {
    return vec4<f32>(f32(prepared_value()));
}
@fragment fn wide() -> @location(0) vec4<f32> {
    return vec4<f32>(f32(pairs[0u].x));
}
@compute @workgroup_size(1) fn unused() {}
"#;

fn names(entries: &[&str]) -> BTreeSet<String> {
    entries.iter().map(|s| s.to_string()).collect()
}

#[test]
fn webgl_selected_raster_keeps_transitive_words_uniforms_and_original_identity() {
    let selected = names(&["original", "paint"]);
    let plain = validate(RASTER.into(), vec![]).unwrap();
    let reference = plain.glsl(Some(&selected)).unwrap();
    let full = format!("{PREPARATION}\n{RASTER}");
    let mixed = validate(full.clone(), vec![]).unwrap();
    let emitted = mixed.glsl(Some(&selected)).unwrap();
    assert_eq!(emitted["wgsl_sha256"], mixed.identity());
    assert_eq!(emitted["stages"], reference["stages"]);
    let stages = &emitted["stages"];
    assert_eq!(stages.as_object().unwrap().len(), 2);
    let inputs = stages["paint"]["resources"].as_array().unwrap();
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0]["slot"], 1);
    assert_eq!(inputs[0]["kind"], "texture");
    assert_eq!(inputs[1]["slot"], 3);
    assert_eq!(inputs[1]["kind"], "uniform");
    assert_eq!(stages["original"]["resources"][0]["slot"], 1);
    assert_eq!(mixed.wgsl, full);
    assert_eq!(mixed.module.entry_points.len(), 6);
}

#[test]
fn webgl_compacts_each_stage_and_reflects_remapped_bindings() {
    let shader = validate(
        format!(
            "{RASTER}\n{}",
            r#"
            @group(0) @binding(8) var<storage, read> material: array<u32>;
            fn unused_by_other_passes(i:u32) -> u32 { return (i * 31u) ^ 7u; }
            @fragment fn material_color() -> @location(0) vec4<f32> {
                return unpack4x8unorm(unused_by_other_passes(material[0u]));
            }
            "#,
        ),
        vec![],
    )
    .unwrap();
    let all = shader.glsl(None).unwrap();
    let stages = &all["stages"];
    let single = shader.glsl(Some(&names(&["material_color"]))).unwrap();
    // Input selection can legally reorder independent helper definitions.
    // Check the computed interface and the reachable code in both outputs.
    let material = &single["stages"]["material_color"];
    assert_eq!(stages["material_color"]["resources"], material["resources"]);
    assert_eq!(stages["material_color"]["stage"], material["stage"]);
    assert!(material["source"].as_str().unwrap().contains("unused_by_other_passes"));
    assert!(!material["source"].as_str().unwrap().contains("fetch_word"));
    assert_eq!(stages["material_color"]["resources"][0]["slot"], 8);
    assert_eq!(stages["paint"]["resources"][0]["slot"], 1);
    assert_eq!(stages["paint"]["resources"][1]["slot"], 3);
    let helper = "unused_by_other_passes";
    let source = |key: &str| stages[key]["source"].as_str().unwrap();
    assert!(source("material_color").contains(helper));
    assert!(!source("original").contains(helper));
    assert!(!source("paint").contains(helper));
    assert!(!source("material_color").contains("fetch_word"));
}

#[test]
fn webgl_selection_rejects_nonportable_dependencies_and_unknown_entries() {
    let mixed = validate(format!("{RASTER}\n{PREPARATION}"), vec![]).unwrap();
    for (keys, error) in [
        (&["paint", "prepared"][..], "writable storage"),
        (&["wide"][..], "read-only array<u32>"),
        (&["unused"][..], "does not support Compute"),
        (&["original", "missing"][..], "missing WebGL2 entry points"),
        (&["fetch_word"][..], "missing WebGL2 entry points"),
        (&[][..], "missing WebGL2 entry points"),
    ] {
        let why = mixed.glsl(Some(&names(keys))).unwrap_err();
        assert!(why.contains(error), "{keys:?}: {why}");
    }
    assert!(mixed.glsl(None).unwrap_err().contains("writable storage"));
}

#[test]
fn webgl_selected_raster_without_texture_lowering_skips_compute_only_storage() {
    let shader = validate(
        r#"
        @group(0) @binding(4) var<storage,read_write> scratch: array<u32>;
        @compute @workgroup_size(1) fn prepare() { scratch[0u] = 7u; }
        @vertex fn point() -> @builtin(position) vec4<f32> { return vec4<f32>(1.0); }
        "#
        .into(),
        vec![],
    )
    .unwrap();
    let result = shader.glsl(Some(&names(&["point"]))).unwrap();
    assert_eq!(result["stages"]["point"]["resources"], json!([]));
    assert!(shader.glsl(None).is_err());
}

#[test]
fn webgl_resolves_global_words_despite_shadowed_locals_and_parameters() {
    let source = r#"
        fn hall(flags:u32)->u32 {
            let skin=flags>>8u;
            return select(10u,20u,skin==1u || skin>=7u);
        }
        fn local_word(skin:vec2<u32>)->u32 { return skin[1u]; }
        @group(0) @binding(15) var<storage,read> skin:array<u32>;
        fn read_word(i:u32)->u32 { return skin[i]; }
        @fragment fn color() -> @location(0) vec4<f32> {
            let n=arrayLength(&skin);
            let flags=read_word(0u);
            let part=local_word(vec2<u32>(n,skin[1u]));
            return vec4<f32>(f32(hall(flags)+part));
        }
    "#;
    let shader = validate(source.into(), vec![]).unwrap();
    let lowered = words::for_gl(&shader, Some(&shader.module))
        .unwrap()
        .unwrap();
    assert!(lowered.wgsl.contains("let skin=flags>>8u"));
    assert!(lowered.wgsl.contains("return skin[1u]"));
    assert!(lowered.wgsl.contains("inkTexel_length_skin()"));
    assert_eq!(lowered.wgsl.matches("inkTexel_read_skin(u32(").count(), 2);
    let selected = shader.glsl(Some(&names(&["color"]))).unwrap();
    assert_eq!(selected["stages"], shader.glsl(None).unwrap()["stages"]);
    assert_eq!(selected["wgsl_sha256"], shader.identity());
    assert_eq!(selected["stages"]["color"]["resources"][0]["slot"], 15);
    assert_eq!(shader.wgsl, source);

    let alias = source.replace("return skin[i];", "let table = &skin; return (*table)[i];");
    let shader = validate(alias, vec![]).unwrap();
    let why = shader.glsl(Some(&names(&["color"]))).unwrap_err();
    assert!(why.contains("unsupported WebGL2 use of skin"), "{why}");
}
