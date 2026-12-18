#![cfg(ink_bundled_guest)]
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use verified_language::{
    packages::{self, Archive, Unit},
    sandbox::{composition::*, Policy, Session},
};

const EVENT: &str = "ink:sample.counter/v1/changed";
const CURRENT: &str = "ink:sample.counter/v1/Current";

struct Package(Vec<u8>, Policy);
impl Package {
    fn member(&self) -> Member<'_> {
        Member {
            archive: &self.0,
            policy: self.1.clone(),
        }
    }
    fn sample(name: &str) -> Self {
        let path = Path::new("examples/packages").join(name);
        Self(
            serde_json::to_vec(&packages::open(&path, None).unwrap()).unwrap(),
            serde_json::from_slice(&std::fs::read(path.join("host-policy.json")).unwrap()).unwrap(),
        )
    }
    fn standalone(code: &str, exports: &[&str], entry: &str) -> Self {
        let root:Unit = serde_json::from_value(json!({
            "manifest":{"format":1,"name":"sample.library","version":"1.0.0","entry":"lib.ink","files":["lib.ink"],"exports":exports},
            "sources":{"lib.ink":code}
        })).unwrap();
        Self::new(Archive::new(root, Default::default()).unwrap(), entry)
    }
    fn new(archive: Archive, entry: &str) -> Self {
        let policy = serde_json::from_value(json!({
            "package_sha256":archive.identity().unwrap(),"entries":{(entry):{}}
        }))
        .unwrap();
        Self(serde_json::to_vec(&archive).unwrap(), policy)
    }
}
fn pair<'a>(a: &'a Package, b: &'a Package) -> BTreeMap<String, Member<'a>> {
    BTreeMap::from([("a".into(), a.member()), ("b".into(), b.member())])
}
fn chain(a: &str, b: &str) -> Plan {
    serde_json::from_value(json!({"format":1,"stages":[
        {"id":"b","entry":b,"arguments":[{"from":"a"}]},
        {"id":"a","entry":a,"arguments":[{"input":"n"}]}
    ],"outputs":["b"]}))
    .unwrap()
}
fn inputs(n: u32) -> BTreeMap<String, Value> {
    BTreeMap::from([("n".into(), json!(n))])
}
fn check_error<T>(res: Result<T, String>, msg: &str) {
    let err = res.err().expect("expected rejection");
    assert!(err.contains(msg), "{err} (expected {msg})");
}

#[test]
fn process_worker_links_the_same_plan_and_rolls_back_the_whole_review() {
    use verified_language::sandbox::process::{Mode, ProcessLimits, Worker};
    let a = Package::sample("draw");
    let b = Package::sample("counter");
    let binding = || BTreeMap::from([("sample".into(), a.member()), ("total".into(), b.member())]);
    let plan: Plan =
        serde_json::from_str(include_str!("../examples/composition/plan.json")).unwrap();
    let args = serde_json::from_str(include_str!("../examples/composition/inputs.json")).unwrap();
    let mut direct = Composition::link(plan.clone(), binding(), Budget::default()).unwrap();
    let spawn = || {
        Worker::spawn(
            Path::new(env!("CARGO_BIN_EXE_ink")),
            Mode::Local,
            ProcessLimits::default(),
        )
        .unwrap()
    };
    let mut worker = spawn();
    let stages = BTreeMap::from([
        ("sample".to_string(), api(&a)),
        ("total".to_string(), api(&b)),
    ]);
    let files = stages
        .iter()
        .map(|(id, api)| (id.clone(), serde_json::to_vec(api).unwrap()))
        .collect::<BTreeMap<_, _>>();
    let interfaces = files
        .iter()
        .map(|(k, v)| (k.clone(), v.as_slice()))
        .collect();
    assert_eq!(
        worker.plan(&plan, &interfaces, &[]).unwrap(),
        serde_json::to_value(plan.preflight(&stages, &[]).unwrap()).unwrap()
    );
    assert!(worker.plan(&plan, &interfaces, &[b"bad metadata"]).is_err());
    assert!(worker.save().is_err());
    assert!(worker
        .compose(
            &plan,
            binding(),
            Budget {
                stages: 1,
                ..Budget::default()
            },
            None
        )
        .is_err());
    let loaded = worker
        .compose(&plan, binding(), Budget::default(), None)
        .unwrap();
    assert_eq!(
        loaded["description"],
        serde_json::to_value(direct.description()).unwrap()
    );
    let first = worker.save().unwrap();
    let review = worker.step(&args).unwrap();
    assert_eq!(review.preview()["sample"].result, 3);
    assert_eq!(review.preview()["total"].result, json!({"value":3}));
    // Compare identical histories, including the speculative call. Rejecting
    // recreates the machines and reloads their last accepted state.
    let proposal = direct.propose(&args).unwrap();
    assert_eq!(
        serde_json::to_value(review.preview()).unwrap(),
        serde_json::to_value(proposal.calls).unwrap()
    );
    let ticket = proposal.ticket;
    direct.reject(ticket).unwrap();
    drop(review);
    assert_eq!(worker.save().unwrap(), first);
    for id in ["sample", "total"] {
        assert!(worker.pending(Some(id)).unwrap().is_empty());
        assert_eq!(worker.status(Some(id)).unwrap().faults, 0);
    }
    let result = worker.step(&args).unwrap().accept().unwrap();
    let expected = direct.invoke_validated(&args, |_| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        serde_json::to_value(&expected).unwrap()
    );
    let mut bytes = serde_json::to_vec(&direct.checkpoint()).unwrap();
    bytes.push(b'\n');
    assert_eq!(worker.save().unwrap(), bytes);
    worker.disable(Some("total")).unwrap();
    assert!(worker.step(&args).is_err());
    assert_eq!(worker.save().unwrap(), bytes);
    worker.recover(Some("total")).unwrap();
    worker.close();
    let mut restored = spawn();
    restored
        .compose(&plan, binding(), Budget::default(), Some(&bytes))
        .unwrap();
    assert_eq!(
        restored.pending(Some("total")).unwrap(),
        result.stages["total"].events
    );
    restored.acknowledge(Some("total"), 1, 0).unwrap();
    assert!(restored.pending(Some("total")).unwrap().is_empty());
    let resumed = restored.step(&args).unwrap().accept().unwrap();
    assert_eq!(resumed.outputs["total"], json!({"value":6}));
}

#[test]
fn weighted_source_and_separate_state_match_independent_sessions() {
    let sample = Package::sample("draw");
    let total = Package::sample("counter");
    let bind = || {
        BTreeMap::from([
            ("sample".into(), sample.member()),
            ("total".into(), total.member()),
        ])
    };
    let mut plan: Plan =
        serde_json::from_str(include_str!("../examples/composition/plan.json")).unwrap();
    let mut g = Composition::link(plan.clone(), bind(), Budget::default()).unwrap();
    let d = g.description();
    assert_eq!(d.order, ["sample", "total"]);
    assert_eq!(d.inputs.keys().collect::<Vec<_>>(), ["seed", "slot"]);
    assert_eq!(
        d.effects[CURRENT].writers.iter().collect::<Vec<_>>(),
        ["total"]
    );
    assert_eq!(
        d.effects[EVENT].emitters.iter().collect::<Vec<_>>(),
        ["total"]
    );
    assert!(d.stages["sample"].requires.writes.is_empty());
    assert_eq!(d.reservation.stages, 2);
    let mut a = Session::new(&sample.0, sample.1.clone()).unwrap();
    let mut b = Session::new(&total.0, total.1.clone()).unwrap();
    for slot in 0..8 {
        let args = BTreeMap::from([("seed".into(), json!(17)), ("slot".into(), json!(slot))]);
        let drawn = a.invoke("draw", &json!([17, slot])).unwrap().result;
        let expected = b.invoke("add", &json!([drawn])).unwrap();
        let receipt = g
            .invoke_validated(&args, |review| {
                assert_eq!(review.calls["sample"].result, drawn);
                assert_eq!(review.calls["total"].events, expected.events);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            receipt.outputs,
            BTreeMap::from([("total".into(), expected.result)])
        );
        assert_eq!(receipt.stages["total"].events, expected.events);
        assert_eq!(g.member("total").unwrap().save(), b.save());
    }
    plan.stages.reverse();
    let checkpoint = g.checkpoint();
    let mut resumed =
        Composition::resume(plan.clone(), bind(), Budget::default(), checkpoint.clone()).unwrap();
    assert_eq!(resumed.checkpoint(), checkpoint);
    resumed.acknowledge("total", 8, 0).unwrap();
    assert!(resumed.member("total").unwrap().save().pending.is_empty());
    let mut damaged = checkpoint.clone();
    damaged.members.get_mut("total").unwrap().checkpoint[0] ^= 1;
    assert!(Composition::resume(plan.clone(), bind(), Budget::default(), damaged).is_err());
    plan.outputs.push("sample".into());
    check_error(
        Composition::resume(plan, bind(), Budget::default(), checkpoint),
        "does not match",
    );
}

#[test]
fn link_checks_edges_grants_and_reservations_before_invoking_anything() {
    let a = Package::sample("counter");
    let mut b = Package::sample("counter");
    let budgets = Budget::default();
    let plan = chain("clamp", "add");
    let mut cycle = plan.clone();
    cycle.stages[1].arguments[0] = Source::From("b".into());
    check_error(Composition::link(cycle, pair(&a, &b), budgets), "cycle");
    for (nonexistent, reason) in [("missing", "private"), ("cap", "private")] {
        check_error(
            Composition::link(chain("clamp", nonexistent), pair(&a, &b), budgets),
            reason,
        );
    }
    let mut bad = plan.clone();
    bad.stages[0].id = "a".into();
    check_error(Composition::link(bad, pair(&a, &b), budgets), "duplicate");
    check_error(
        Composition::link(chain("add", "clamp"), pair(&a, &b), budgets),
        "type or public API mismatch",
    );
    check_error(
        Composition::link(
            plan.clone(),
            pair(&a, &b),
            Budget {
                memory_bytes: 50 << 20,
                ..budgets
            },
        ),
        "aggregate memory",
    );
    check_error(
        Composition::link(
            plan.clone(),
            pair(&a, &b),
            Budget {
                transfer_bytes: 123,
                ..budgets
            },
        ),
        "aggregate transfer",
    );
    check_error(
        Composition::link(
            plan.clone(),
            pair(&a, &b),
            Budget {
                events: 12,
                ..budgets
            },
        ),
        "aggregate events",
    );
    b.1.entries.get_mut("add").unwrap().writes.clear();
    check_error(
        Composition::link(plan.clone(), pair(&a, &b), budgets),
        "checked effects",
    );
    b.1.limits.call_fuel = u64::MAX;
    check_error(
        Composition::link(
            plan,
            pair(&a, &b),
            Budget {
                call_fuel: u64::MAX,
                ..budgets
            },
        ),
        "aggregate call_fuel",
    );
}

#[test]
fn checked_nominal_types_unify_through_shared_dependencies_only() {
    let a = Package::sample("counter");
    let root:Unit=serde_json::from_value(json!({
        "manifest":{"format":1,"name":"sample.projector","version":"1.0.0","entry":"lib.ink","files":["lib.ink"],"exports":["take"],
                    "dependencies":{"counter":{"name":"sample.counter","version":"^1.0"}}},
        "sources":{"lib.ink":"module Projector; import \"pkg:counter\" as c; fn take(x:c.Count)->u32{return x.value;}"}
    })).unwrap();
    let unit = serde_json::from_slice::<Archive>(&a.0).unwrap().root;
    let b = Package::new(
        Archive::new(root, BTreeMap::from([("sample.counter".into(), unit)])).unwrap(),
        "take",
    );
    let mut graph =
        Composition::link(chain("add", "take"), pair(&a, &b), Budget::default()).unwrap();
    assert_eq!(
        graph.description().stages["a"].result.owners["sample.counter"],
        graph.description().stages["a"].api_sha256
    );
    assert_eq!(
        graph
            .invoke_validated(&inputs(17), |_| Ok(()))
            .unwrap()
            .outputs["b"],
        17
    );
    let source="module Library; record Row{value:u32,} fn produce(x:u32)->Row{return Row{value:x};} fn consume(x:Row)->u32{return 1;}";
    let exports = ["Row", "produce", "consume"];
    let a = Package::standalone(source, &exports, "produce");
    let altered = source
        .replace("value:u32", "value:Bool")
        .replace("value:x", "value:true");
    let b = Package::standalone(&altered, &exports, "consume");
    check_error(
        Composition::link(chain("produce", "consume"), pair(&a, &b), Budget::default()),
        "type or public API mismatch",
    );
    let b = Package::standalone(&source.replace("return 1", "return 2"), &exports, "consume");
    let mut graph =
        Composition::link(chain("produce", "consume"), pair(&a, &b), Budget::default()).unwrap();
    assert_eq!(
        graph
            .invoke_validated(&inputs(17), |_| Ok(()))
            .unwrap()
            .outputs["b"],
        2
    );
}

#[test]
fn same_resource_names_are_private_and_late_faults_rollback_every_member() {
    let a = Package::sample("counter");
    let mut b = Package::sample("counter");
    b.1.channels
        .get_mut(EVENT)
        .unwrap()
        .integers
        .insert("/value".into(), [0, 20]);
    b.1.limits.disable_after = 1;
    let mut plan = chain("add", "add");
    plan.stages[0].arguments[0] = Source::Input("m".into());
    let args = |n, m| BTreeMap::from([("n".into(), json!(n)), ("m".into(), json!(m))]);
    let mut g = Composition::link(plan, pair(&a, &b), Budget::default()).unwrap();
    assert_eq!(g.description().effects[CURRENT].writers.len(), 2);
    g.invoke_validated(&args(5, 10), |_| Ok(())).unwrap();
    let saved = g.checkpoint();
    check_error(g.propose(&args(8, 20)), "constraint");
    assert_eq!(g.checkpoint(), saved);
    assert!(g.member("b").unwrap().disabled());
    assert_eq!(g.member("a").unwrap().faults(), 0);
    check_error(g.propose(&args(1, 2)), "disabled");
    g.recover("b").unwrap();
    let t = g.propose(&args(1, 2)).unwrap().ticket;
    assert_eq!(g.checkpoint(), saved);
    check_error(g.propose(&args(1, 2)), "awaiting");
    assert!(g.acknowledge("a", 1, 0).is_err());
    assert!(g.accept(t + 1).is_err());
    g.disable("b").unwrap();
    assert!(g.accept(t).is_err());
    g.recover("b").unwrap();
    check_error(
        g.invoke_validated(&args(1, 2), |_| Err("declined".into())),
        "declined",
    );
    assert_eq!(g.checkpoint(), saved);
    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = g.invoke_validated(&args(1, 2), |_| std::panic::resume_unwind(Box::new("stop")));
    }));
    assert!(err.is_err());
    assert_eq!(g.checkpoint(), saved);
    let receipt = g.invoke_validated(&args(1, 2), |_| Ok(())).unwrap();
    assert_eq!(receipt.stages["a"].events[0].value["value"], 6);
    assert_eq!(receipt.stages["b"].events[0].value["value"], 12);
    assert_eq!(receipt.stages["a"].version, 2);
    assert_eq!(receipt.stages["b"].version, 2);
    assert!(g.reject(t).is_err());
}

#[test]
fn application_rejection_is_atomic_without_quarantining_either_side() {
    let a = Package::sample("counter");
    let b = Package::standalone(
        "module Library; change decline(x:u32)->Result<u32,u32>{return Err(x);} ",
        &["decline"],
        "decline",
    );
    let mut plan = chain("add", "decline");
    plan.stages[0].arguments[0] = Source::Input("n".into());
    let mut g = Composition::link(plan, pair(&a, &b), Budget::default()).unwrap();
    let saved = g.checkpoint();
    for _ in 0..4 {
        check_error(g.propose(&inputs(7)), "change rolled back");
        assert_eq!(g.checkpoint(), saved);
    }
    for id in ["a", "b"] {
        assert_eq!(g.member(id).unwrap().faults(), 0);
    }
}

#[test]
fn repeated_edges_count_against_receiving_argument_limit() {
    let a = Package::sample("counter");
    let mut b = Package::standalone(
        "module Library; fn combine(x:u32,y:u32)->u32{return x+y;}",
        &["combine"],
        "combine",
    );
    b.1.limits.argument_bytes = 6;
    let mut plan = chain("clamp", "combine");
    plan.stages[0].arguments.push(Source::From("a".into()));
    let mut g = Composition::link(plan, pair(&a, &b), Budget::default()).unwrap();
    assert!(g.propose(&BTreeMap::new()).is_err());
    check_error(g.propose(&inputs(10)), "argument transfer limit");
    assert_eq!(g.member("a").unwrap().faults(), 0);
    assert_eq!(
        g.invoke_validated(&inputs(2), |_| Ok(())).unwrap().outputs["b"],
        4
    );
}

#[test]
fn local_mutable_values_are_not_ports_even_inside_public_records() {
    let a = Package::sample("counter");
    let b=Package::standalone("module Library; record Local{items:Buffer<u32>,} fn wrap(x:u32)->Local{return Local{items:buffer([x])};}", &["Local","wrap"],"wrap");
    check_error(
        Composition::link(chain("clamp", "wrap"), pair(&a, &b), Budget::default()),
        "transferable",
    );
}

fn api(p: &Package) -> packages::Interface {
    let a: Archive = serde_json::from_slice(&p.0).unwrap();
    a.compile(Default::default())
        .unwrap()
        .1
        .remove(&a.root.manifest.name)
        .unwrap()
}

#[test]
fn public_pin_is_independent_of_implementation_but_cannot_grant_or_bypass() {
    let a = Package::sample("counter");
    let code = "module Library; fn adjust(x:u32)->u32{return x+1;}";
    let build = |code: &str| Package::standalone(code, &["adjust"], "adjust");
    let b = build(code);
    let mut plan = chain("clamp", "adjust");
    let report = plan
        .preflight(
            &BTreeMap::from([("a".into(), api(&a)), ("b".into(), api(&b))]),
            &[],
        )
        .unwrap();
    plan.interface_sha256 = Some(report.interface_sha256.clone());
    let budget = Budget::default();
    let original = Composition::link(plan.clone(), pair(&a, &b), budget).unwrap();
    assert_eq!(
        original.description().interface_sha256,
        report.interface_sha256
    );
    let mut changed = build(&code.replace("x+1", "x+2"));
    let mut graph = Composition::link(plan.clone(), pair(&a, &changed), budget).unwrap();
    assert_eq!(
        graph.description().interface_sha256,
        report.interface_sha256
    );
    assert_ne!(
        graph.description().plan_sha256,
        original.description().plan_sha256
    );
    assert_eq!(
        graph
            .invoke_validated(&inputs(7), |_| Ok(()))
            .unwrap()
            .outputs["b"],
        9
    );
    check_error(
        Composition::resume(
            plan.clone(),
            pair(&a, &changed),
            budget,
            original.checkpoint(),
        ),
        "does not match",
    );
    changed.1.package_sha256 = b.1.package_sha256.clone();
    check_error(
        Composition::link(plan.clone(), pair(&a, &changed), budget),
        "host pin",
    );
    let mut denied = build(code);
    denied.1.entries.clear();
    check_error(
        Composition::link(plan.clone(), pair(&a, &denied), budget),
        "denied",
    );
    let different = build("module Library; fn adjust(x:u32)->Bool{return x>0;}");
    check_error(
        Composition::link(plan.clone(), pair(&a, &different), budget),
        "pin changed",
    );
    plan.stages[1].arguments[0] = Source::Input("other".into());
    check_error(Composition::link(plan, pair(&a, &b), budget), "pin changed");
}
