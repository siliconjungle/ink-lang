//! A binary32 vector parameter that a pure function only reads component by
//! component is borrowed at the JavaScript boundary, as a record that is only
//! read field by field already is. The kernel rounds each component where it
//! reads it, so results are those of the reference evaluator; a vector that is
//! observed as a whole keeps its eager converted image.
use std::{fs, process::Command};
use verified_language::{core::CheckedModule, eval, syntax::parse};

const SOURCE: &str = r#"module Vectors;
fn first(v:Vec3<f32>)->f32{return v.x;}
pub fn kick(vs:List<Vec3<f32>>,dt:f32,g:Vec3<f32>)->List<Vec3<f32>>{return vs.map(fn(v)=>vec3(v.x+g.x*dt,v.y+g.y*dt,v.z+g.z*dt));}
pub fn drift(ps:List<Vec3<f32>>,vs:List<Vec3<f32>>,dt:f32)->List<Vec3<f32>>{return ps.zip(vs,fn(p)=>fn(v)=>vec3(p.x+v.x*dt,p.y+v.y*dt,p.z+v.z*dt));}
pub fn alias(v:Vec3<f32>)->f32{let w=v;return w.z+first(w);}
pub fn kept(vs:List<Vec3<f32>>)->u32{return length(vs.filter(fn(v)=>v.x>0.0));}
pub fn through(vs:List<Vec3<f32>>)->List<f32>{return vs.filter(fn(v)=>v.x>v.z).map(fn(v)=>-v.y);}
pub fn folded(vs:List<Vec3<f32>>)->f32{return foldl(vs,0.0,fn(v)=>fn(acc)=>acc+v.y);}
pub fn picked(vs:List<Vec3<f32>>)->List<f32>{return vs.map(fn(v)=>choose(v.x<v.y,v.x,v.z));}
pub fn equal_parts(vs:List<Vec3<f32>>)->List<Bool>{return vs.map(fn(v)=>v.x==v.y);}
pub fn only_x(vs:List<Vec3<f32>>)->List<f32>{return vs.map(fn(v)=>v.x);}
pub fn summed(vs:List<Vec3<f32>>)->f32{return sum(vs.map(fn(v)=>v.x));}
pub fn summed_kept(vs:List<Vec3<f32>>)->f32{return sum(vs.filter(fn(v)=>v.y>0.0).map(fn(v)=>v.x*v.z));}
pub fn identity(vs:List<Vec3<f32>>)->List<Vec3<f32>>{return vs;}
pub fn whole_equal(a:Vec3<f32>,b:Vec3<f32>)->Bool{return a==b;}
"#;

/// Finite values with awkward bit patterns, both zeros, subnormals, the
/// infinities and NaNs with payloads.
const SPECIAL: [u32; 12] = [
    0x0000_0000, 0x8000_0000, 0x0000_0001, 0x8000_0001, 0x3dcc_cccd, 0xbe4c_cccd, 0x7f7f_ffff,
    0xff7f_ffff, 0x7f80_0000, 0xff80_0000, 0x7fc0_0000, 0x7fa1_2345,
];

fn bits(seed: &mut u64) -> u32 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let draw = (*seed >> 33) as u32;
    if draw % 4 == 0 {
        SPECIAL[(draw / 4) as usize % SPECIAL.len()]
    } else {
        // An ordinary finite value in roughly [-64, 64).
        (((draw % 4096) as f32 - 2048.0) / 32.0).to_bits()
    }
}
fn scalar(seed: &mut u64) -> eval::Value {
    eval::Value::F32(bits(seed))
}
fn vector(seed: &mut u64) -> eval::Value {
    eval::Value::Vector((0..3).map(|_| scalar(seed)).collect())
}
fn vectors(seed: &mut u64, n: usize) -> eval::Value {
    eval::Value::List((0..n).map(|_| vector(seed)).collect())
}
/// Binary32 values as their bit patterns; everything else as itself.
fn encode(v: &eval::Value) -> serde_json::Value {
    match v {
        eval::Value::F32(b) => serde_json::json!({ "f": b }),
        eval::Value::Vector(xs) | eval::Value::List(xs) => xs.iter().map(encode).collect(),
        eval::Value::Bool(b) => (*b).into(),
        eval::Value::U32(n) => (*n).into(),
        other => panic!("unexpected value {other:?}"),
    }
}

#[test]
fn borrowed_vector_components_match_the_reference_and_whole_vectors_stay_captured() {
    let module = CheckedModule::from_source(parse(SOURCE).unwrap()).unwrap();
    let program = module.program();
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut cases = vec![];
    for round in 0..40 {
        let n = [0, 1, 2, 7, 33][round % 5];
        let calls: Vec<(&str, Vec<eval::Value>)> = vec![
            ("kick", vec![vectors(&mut seed, n), scalar(&mut seed), vector(&mut seed)]),
            ("drift", vec![vectors(&mut seed, n), vectors(&mut seed, n + round % 2), scalar(&mut seed)]),
            ("alias", vec![vector(&mut seed)]),
            ("kept", vec![vectors(&mut seed, n)]),
            ("through", vec![vectors(&mut seed, n)]),
            ("folded", vec![vectors(&mut seed, n)]),
            ("picked", vec![vectors(&mut seed, n)]),
            ("equal_parts", vec![vectors(&mut seed, n)]),
            ("only_x", vec![vectors(&mut seed, n)]),
            ("summed", vec![vectors(&mut seed, n)]),
            ("summed_kept", vec![vectors(&mut seed, n)]),
            ("identity", vec![vectors(&mut seed, n)]),
            ("whole_equal", vec![vector(&mut seed), vector(&mut seed)]),
        ];
        for (name, args) in calls {
            let mut fuel = 10_000_000;
            let expected = eval::call(program, name, args.clone(), &mut fuel).unwrap();
            cases.push(serde_json::json!({
                "name": name,
                "args": args.iter().map(encode).collect::<Vec<_>>(),
                "expected": encode(&expected),
            }));
        }
    }
    let root = std::env::temp_dir().join(format!("ink-vector-input-demand-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("module.mjs"), ink_lowering_js::lower(&module).unwrap().javascript).unwrap();
    fs::write(root.join("cases.json"), serde_json::to_vec(&cases).unwrap()).unwrap();
    fs::write(
        root.join("test.mjs"),
        r#"
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {functions as f} from './module.mjs';
const view=new DataView(new ArrayBuffer(4));
const number=bits=>{view.setUint32(0,bits);return view.getFloat32(0);};
const pattern=value=>{view.setFloat32(0,value);return view.getUint32(0);};
// The public form: a Number when finite, the exact bits otherwise.
const publicValue=v=>Array.isArray(v)?v.map(publicValue):v&&typeof v==='object'?(Number.isFinite(number(v.f))?number(v.f):{F32Bits:v.f}):v;
const observed=v=>Array.isArray(v)?v.map(observed):typeof v==='number'?{f:pattern(v)}:v&&typeof v==='object'?{f:v.F32Bits}:v;
// The reference evaluator carries a NaN's payload and sign. This target keeps
// neither, so every expected NaN collapses to the canonical one.
const canonical=v=>Array.isArray(v)?v.map(canonical):v&&typeof v==='object'?{f:Number.isNaN(number(v.f))?0x7fc00000:v.f}:v;
const cases=JSON.parse(fs.readFileSync(new URL('./cases.json',import.meta.url)));
const integers=new Set(['kept']);
for(const {name,args,expected} of cases){
  const input=args.map(publicValue);
  const result=f[name](...input);
  assert.deepStrictEqual(integers.has(name)?result:observed(result),canonical(expected),name+' '+JSON.stringify(args));
}
assert.ok(cases.length>=500);

// A host Number that is not yet a binary32 value is rounded where the kernel
// reads it: the result is that of the rounded input.
const raw=[[0.1,0.2,0.3],[1e-50,-1e-50,1/3],[16777217,-16777217,2.5],[1,0.5,1],[16777217,1,1]];
const rounded=raw.map(v=>v.map(Math.fround));
for(const [name,a,b] of [
  ['kick',[raw,0.1,raw[0]],[rounded,Math.fround(0.1),rounded[0]]],
  ['drift',[raw,raw,0.7],[rounded,rounded,Math.fround(0.7)]],
  ['alias',[raw[1]],[rounded[1]]],['kept',[raw],[rounded]],['through',[raw],[rounded]],
  ['folded',[raw],[rounded]],['picked',[raw],[rounded]],['equal_parts',[raw],[rounded]],['only_x',[raw],[rounded]],
  ['summed',[raw],[rounded]],['summed_kept',[raw],[rounded]],
]){
  const x=f[name](...a),y=f[name](...b);
  assert.deepStrictEqual(observed(x),observed(y),name);
}
assert.ok(Object.is(f.only_x([[-0,1,2]])[0],-0));

// Component demand: a component the body never reads is never read from the
// host vector, and nothing is read before the kernel asks for it.
const reads=[];
const watched=v=>new Proxy(v,{get(target,key,receiver){if(typeof key==='string'&&/^[0-9]+$/.test(key))reads.push(key);return Reflect.get(target,key,receiver);}});
assert.deepStrictEqual(f.only_x([watched([1,2,3]),watched([4,5,6])]),[1,4]);
assert.deepStrictEqual(reads,['0','0']);
reads.length=0;
assert.equal(f.kept([watched([1,2,3]),watched([-1,5,6])]),1);
assert.deepStrictEqual(reads,['0','0']);
reads.length=0;
assert.equal(f.alias(watched([1,2,3])),4);
assert.deepStrictEqual(reads.slice().sort(),['0','2']);

// A vector observed as a whole still has its complete image taken once, at
// the boundary: every component is read exactly once, in order, and the
// result does not alias the caller's vector.
reads.length=0;
const whole=[watched([0.1,2,3])];
const same=f.identity(whole);
assert.deepStrictEqual(reads,['0','1','2']);
assert.notEqual(same[0],whole[0]);
assert.deepStrictEqual(same,[[Math.fround(0.1),2,3]]);
reads.length=0;
assert.equal(f.whole_equal(watched([0.1,2,3]),[Math.fround(0.1),2,3]),true);
assert.deepStrictEqual(reads,['0','1','2']);
"#,
    )
    .unwrap();
    let output = Command::new("node").arg(root.join("test.mjs")).output().unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}
