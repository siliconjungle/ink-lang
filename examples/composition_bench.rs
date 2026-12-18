//! Compare the same successful work with and without a checked, atomic plan.
//! The independent baseline is *not* safe for fallible multi-package updates.
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path, time::Instant};
use verified_language::{
    packages,
    sandbox::{composition::*, Policy, Save, Session},
    LangResult,
};

struct Package {
    bytes: Vec<u8>,
    policy: Policy,
}
impl Package {
    fn load(name: &str) -> LangResult<Self> {
        let path = Path::new("examples/packages").join(name);
        let archive = packages::open(&path, None)?;
        let bytes = serde_json::to_vec(&archive).map_err(|e| e.to_string())?;
        let policy = serde_json::from_slice(
            &std::fs::read(path.join("host-policy.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self { bytes, policy })
    }
    fn member(&self) -> Member<'_> {
        Member {
            archive: &self.bytes,
            policy: self.policy.clone(),
        }
    }
    fn session(&self) -> LangResult<Session> {
        Session::new(&self.bytes, self.policy.clone())
    }
}
struct Sample {
    link: u128,
    calls: Vec<u128>,
    fuel: u64,
    rows: Vec<Value>,
    saves: BTreeMap<String, Save>,
}
const ROUNDS: u32 = 21;
fn independent(draw: &Package, total: &Package) -> LangResult<Sample> {
    let begin = Instant::now();
    let mut a = draw.session()?;
    let mut b = total.session()?;
    let link = begin.elapsed().as_nanos();
    let (mut calls, mut rows, mut fuel) = (Vec::new(), Vec::new(), 0);
    for slot in 0..ROUNDS {
        let begin = Instant::now();
        let draw = a.invoke("draw", &json!([17, slot]))?;
        let out = b.invoke("add", &json!([draw.result]))?;
        calls.push(begin.elapsed().as_nanos());
        fuel += draw.usage.fuel + out.usage.fuel;
        rows.push(json!([draw.result, out.result, out.events]));
        b.acknowledge(out.version, 0)?;
    }
    Ok(Sample {
        link,
        calls,
        fuel,
        rows,
        saves: BTreeMap::from([
            ("sample".into(), a.save().clone()),
            ("total".into(), b.save().clone()),
        ]),
    })
}
fn linked(draw: &Package, total: &Package, plan: Plan) -> LangResult<Sample> {
    let begin = Instant::now();
    let members = BTreeMap::from([
        ("sample".into(), draw.member()),
        ("total".into(), total.member()),
    ]);
    let mut g = Composition::link(plan, members, Budget::default())?;
    let link = begin.elapsed().as_nanos();
    let (mut calls, mut rows, mut fuel) = (Vec::new(), Vec::new(), 0);
    for slot in 0..ROUNDS {
        let begin = Instant::now();
        let input = BTreeMap::from([("seed".into(), json!(17)), ("slot".into(), json!(slot))]);
        let mut draw = Value::Null;
        let receipt = g.invoke_validated(&input, |review| {
            draw = review.calls["sample"].result.clone();
            Ok(())
        })?;
        calls.push(begin.elapsed().as_nanos());
        let stage = &receipt.stages["total"];
        fuel += stage.usage.fuel + receipt.stages["sample"].usage.fuel;
        rows.push(json!([draw, receipt.outputs["total"], stage.events]));
        g.acknowledge("total", stage.version, 0)?;
    }
    Ok(Sample {
        link,
        calls,
        fuel,
        rows,
        saves: g.checkpoint().members,
    })
}
fn summarize(xs: &[Sample]) -> Value {
    // Admission builds different metadata for the two modes. Report actual
    // per-mode metering separately and check that each mode replays exactly.
    assert!(xs.iter().all(|s| s.fuel == xs[0].fuel));
    let mut start = xs.iter().map(|x| x.link).collect::<Vec<_>>();
    let mut calls = xs
        .iter()
        .flat_map(|x| x.calls.iter().copied())
        .collect::<Vec<_>>();
    start.sort_unstable();
    calls.sort_unstable();
    json!({"runs":start.len(),"calls":calls.len(),"link_median_ns":start[start.len()/2],
           "call_median_ns":calls[calls.len()/2],"call_p95_ns":calls[(calls.len()*95).div_ceil(100)-1],
           "round_fuel":xs[0].fuel})
}
fn preview(draw: &Package, counter: &Package) -> LangResult<(Plan, u128)> {
    let mut plan: Plan =
        serde_json::from_str(include_str!("composition/plan.json")).map_err(|e| e.to_string())?;
    let mut apis = BTreeMap::new();
    for (stage, pkg) in [("sample", draw), ("total", counter)] {
        let archive: packages::Archive =
            serde_json::from_slice(&pkg.bytes).map_err(|e| e.to_string())?;
        let (_, mut interfaces) = archive.compile(Default::default())?;
        apis.insert(
            stage.into(),
            interfaces
                .remove(&archive.root.manifest.name)
                .ok_or("missing public API")?,
        );
    }
    let expected = plan.preflight(&apis, &[])?.interface_sha256;
    let mut times = Vec::with_capacity(501);
    for _ in 0..501 {
        let start = Instant::now();
        let result = plan.preflight(&apis, &[])?;
        times.push(start.elapsed().as_nanos());
        assert_eq!(result.interface_sha256, expected);
    }
    times.sort_unstable();
    plan.interface_sha256 = Some(expected);
    Ok((plan, times[250]))
}

fn main() -> LangResult<()> {
    let draw = Package::load("draw")?;
    let counter = Package::load("counter")?;
    let (plan, preview_ns) = preview(&draw, &counter)?;
    let (mut base, mut checked) = (Vec::new(), Vec::new());
    for n in 0..=8 {
        let (a, b) = if n % 2 == 0 {
            (
                independent(&draw, &counter)?,
                linked(&draw, &counter, plan.clone())?,
            )
        } else {
            let b = linked(&draw, &counter, plan.clone())?;
            (independent(&draw, &counter)?, b)
        };
        assert_eq!(a.rows, b.rows);
        assert_eq!(a.saves, b.saves);
        if n != 0 {
            base.push(a);
            checked.push(b);
        }
    }
    println!(
        "{}",
        json!({"identical_rows_events_saves":true,"interface_preview_median_ns":preview_ns,
        "independent":summarize(&base),"linked":summarize(&checked)})
    );
    Ok(())
}
