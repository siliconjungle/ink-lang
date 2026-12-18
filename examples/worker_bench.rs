//! Compare the same guest in the caller and a supervised child. Compare
//! every proposal, accepted outcome, save and acknowledged save byte for byte.
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};
use verified_language::{
    packages,
    sandbox::{
        guest_digest,
        process::{Mode, ProcessLimits, Quota, Worker, WorkerPool},
        Outcome, Policy, Session,
    },
    LangResult,
};

struct Fixture {
    ink: PathBuf,
    archive: Vec<u8>,
    policy: Policy,
    pool: Option<WorkerPool>,
}

impl Fixture {
    fn worker(&self) -> LangResult<Worker> {
        let worker = match &self.pool {
            Some(pool) => pool.spawn(
                1,
                &self.ink,
                Mode::Local,
                ProcessLimits::default(),
                512 << 20,
            )?,
            None => Worker::spawn(&self.ink, Mode::Local, ProcessLimits::default())?,
        };
        if worker.guest_sha256() != guest_digest() {
            return Err("use the same bundled guest for both benchmarks".into());
        }
        Ok(worker)
    }
}

enum Runner {
    Direct(Box<Session>),
    Child(Worker),
}
impl Runner {
    fn new(f: &Fixture, child: bool) -> LangResult<Self> {
        if child {
            let mut w = f.worker()?;
            w.open(&f.archive, &f.policy, None)?;
            Ok(Self::Child(w))
        } else {
            Ok(Self::Direct(Box::new(Session::new(
                &f.archive,
                f.policy.clone(),
            )?)))
        }
    }
    fn save(&mut self) -> LangResult<Vec<u8>> {
        match self {
            Self::Direct(s) => {
                let mut bytes = serde_json::to_vec(s.save()).map_err(|e| e.to_string())?;
                bytes.push(b'\n');
                Ok(bytes)
            }
            Self::Child(w) => w.save(),
        }
    }
    fn call(&mut self, args: &Value, reject: bool) -> LangResult<Outcome> {
        match self {
            Self::Direct(s) => {
                let (id, preview) = s.propose("add", args)?;
                let result = preview.clone();
                if reject {
                    s.reject(id)?;
                } else {
                    assert_eq!(s.accept(id)?, result);
                }
                Ok(result)
            }
            Self::Child(w) => {
                let review = w.propose("add", args)?;
                let result = review.preview().clone();
                if reject {
                    review.reject()?;
                } else {
                    assert_eq!(review.accept()?, result);
                }
                Ok(result)
            }
        }
    }
}

struct Sample {
    start: u128,
    steps: Vec<u128>,
    reloads: Vec<u128>,
    roundtrips: Vec<(Outcome, Vec<u8>, Vec<u8>)>,
}
fn run(f: &Fixture, child: bool) -> LangResult<Sample> {
    let begin = Instant::now();
    let mut host = Runner::new(f, child)?;
    let mut sample = Sample {
        start: begin.elapsed().as_nanos(),
        steps: vec![],
        reloads: vec![],
        roundtrips: vec![],
    };
    let mut prev = host.save()?;
    for i in 0..51 {
        let args = json!([1 + i % 3]);
        let reject = matches!(i, 12 | 36);
        let begin = Instant::now();
        let outcome = host.call(&args, reject)?;
        let stored = host.save()?;
        if reject {
            assert_eq!(&prev, &stored);
        } else {
            let version = outcome.version;
            match &mut host {
                Runner::Direct(s) => s.acknowledge(version, 0)?,
                Runner::Child(w) => w.acknowledge(None, version, 0)?,
            }
        }
        let ack = host.save()?;
        let ns = begin.elapsed().as_nanos();
        if matches!(i, 13 | 37) {
            sample.reloads.push(ns);
        } else if !reject && i > 0 {
            sample.steps.push(ns);
        }
        prev = ack.clone();
        sample.roundtrips.push((outcome, stored, ack));
    }
    Ok(sample)
}

/// A separate worker handling bad input must not perturb a healthy session.
fn isolation(f: &Fixture) -> LangResult<Value> {
    let mut good = Runner::new(f, true)?;
    let mut reference = Runner::new(f, false)?;
    let mut bad = f.worker()?;
    let mut tight = f.policy.limits.clone();
    tight.compile_fuel = 1;
    for i in 0..32 {
        let truncate = (i + 1) * f.archive.len() / 33;
        assert!(bad
            .inspect(&f.archive[..truncate], &f.policy.limits)
            .is_err());
        assert!(bad
            .inspect(&f.archive, &tight)
            .unwrap_err()
            .contains("fuel"));
    }
    bad.open(&f.archive, &f.policy, None)?;
    let initial = bad.save()?;
    for i in 0..64 {
        assert!(bad.propose("private", &json!([])).is_err());
        assert!(bad.propose("add", &json!([false])).is_err());
        if bad.status(None)?.disabled {
            bad.recover(None)?;
        }
        assert_eq!(bad.save()?, initial);
        if i % 8 == 0 {
            let args = json!([i]);
            assert_eq!(good.call(&args, false)?, reference.call(&args, false)?);
            assert_eq!(good.save()?, reference.save()?);
        }
    }
    bad.restrict(ProcessLimits {
        exchanges: 1,
        ..bad.remaining()
    });
    assert_eq!(bad.save()?, initial);
    assert!(bad.save().is_err() && bad.closed());
    assert_eq!(
        good.call(&json!([1]), false)?,
        reference.call(&json!([1]), false)?
    );
    assert_eq!(good.save()?, reference.save()?);
    Ok(json!({"rejected_admissions":64, "denied_or_invalid_calls":128, "peer_commits":9}))
}

fn main() -> LangResult<()> {
    let mut args = std::env::args_os().skip(1);
    let ink = args
        .next()
        .ok_or("pass an absolute path to a trusted ink binary")?;
    let pool = match args.next() {
        None => None,
        Some(a) if a == "--isolated" && args.next().is_none() => {
            Some(WorkerPool::new(Quota::default(), Quota::default())?)
        }
        _ => return Err("worker_bench ABSOLUTE_INK [--isolated]".into()),
    };
    let dir = Path::new("examples/packages/counter");
    let f = Fixture {
        pool,
        ink: ink.into(),
        archive: serde_json::to_vec(&packages::open(dir, None)?).map_err(|e| e.to_string())?,
        policy: serde_json::from_str(include_str!("packages/counter/host-policy.json"))
            .map_err(|e| e.to_string())?,
    };
    let data = |s: Sample| json!({"startup_ns":s.start, "step_ns":s.steps, "reload_ns":s.reloads});
    let mut pairs = vec![];
    for i in 0..6 {
        let a = run(&f, i % 2 != 0)?;
        let b = run(&f, i % 2 == 0)?;
        let (direct, child) = if i % 2 == 0 { (a, b) } else { (b, a) };
        assert_eq!(direct.roundtrips, child.roundtrips);
        pairs.push(json!({"direct":data(direct), "child":data(child)}));
    }
    println!(
        "{}",
        json!({"guest":guest_digest(), "isolated":f.pool.is_some(),"pairs":pairs, "isolation":isolation(&f)?})
    );
    Ok(())
}
