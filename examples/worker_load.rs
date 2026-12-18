//! Local deterministic worker load and fault-injection test. This uses only
//! the counter fixture, never a production endpoint or downloaded guest.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    thread,
    time::Instant,
};
use verified_language::{
    packages,
    sandbox::{
        self,
        process::{Mode, ProcessLimits, Quota, Worker, WorkerPool},
        Policy, Save,
    },
    LangResult,
};

struct Case {
    exe: PathBuf,
    pool: WorkerPool,
    archive: Vec<u8>,
    policy: Policy,
    calls: u64,
}
impl Case {
    fn start(
        &self,
        user: u64,
        policy: &Policy,
        save: Option<&[u8]>,
        revision: u64,
    ) -> LangResult<Worker> {
        let mut w = self.pool.spawn(
            user,
            &self.exe,
            Mode::Local,
            ProcessLimits::default(),
            512 << 20,
        )?;
        assert!(w.isolation().is_some());
        assert_eq!(w.guest_sha256(), sandbox::guest_digest());
        assert_eq!(w.open(&self.archive, policy, save)?.version, Some(revision));
        Ok(w)
    }
    fn trace(&self, user: u64) -> LangResult<Value> {
        let mut w = self.start(user, &self.policy, None, 0)?;
        let mut checkpoint = w.save()?;
        let mut digest = Sha256::new();
        let mut durations = Vec::new();
        let mut counts = [0u64; 4];
        let mut max_memory = 0;
        let mut max_heap = 0;
        let mut current = 0u32;
        let start = Instant::now();
        for n in 1..=self.calls {
            if user == 1 && n % 40 == 0 {
                w.propose("add", &json!([1]))?.reject()?;
                assert_eq!(w.save()?, checkpoint);
                assert!(w.pending(None)?.is_empty());
                counts[0] += 1;
            }
            if user == 2 && n % 100 == 0 {
                for i in 1..=3 {
                    assert!(w.propose("add", &json!(["bad"])).is_err());
                    let status = w.status(None)?;
                    assert_eq!(status.disabled, i == 3);
                    assert_eq!(status.faults, i);
                    assert_eq!(w.save()?, checkpoint);
                    counts[1] += 1;
                }
                assert!(w.propose("add", &json!([1])).is_err());
                w.recover(None)?;
                assert_eq!(w.save()?, checkpoint);
                counts[2] += 1;
            }
            let restart = user == 3 && (n % 1500 == 0 || n == 100);
            if restart {
                // Retire mid-review without sending accept or reject.
                w.propose("add", &json!([5]))?.abort();
                w = self.start(user, &self.policy, Some(&checkpoint), n - 1)?;
                assert_eq!(w.save()?, checkpoint);
                assert!(w.pending(None)?.is_empty());
                counts[3] += 1;
            }
            let delta = [3u32, 7, 15, 0xfffffff7, 0xffffffff, 31, 0xffffffbf][(n as usize - 1) % 7];
            current = current.wrapping_add(delta).min(100);
            let t = Instant::now();
            let p = w.propose("add", &json!([delta]))?;
            let expected = p.preview().clone();
            assert_eq!(expected.result, json!({"value":current}));
            assert!(expected.committed);
            assert_eq!(expected.version, n);
            assert_eq!(expected.events.len(), 1);
            let e = &expected.events[0];
            assert_eq!((e.commit, e.position), (n, 0));
            assert_eq!(e.channel, "ink:sample.counter/v1/changed");
            assert_eq!(e.value, expected.result);
            assert_eq!(p.accept()?, expected);
            let before = w.save()?;
            w.acknowledge(None, n, 0)?;
            checkpoint = w.save()?;
            durations.push(t.elapsed().as_nanos() as u64);
            if restart {
                max_heap = max_heap.max(w.heap_usage()?.peak_reserved_bytes);
                w.close();
                w = self.start(user, &self.policy, Some(&before), n)?;
                assert_eq!(w.pending(None)?, expected.events);
                w.acknowledge(None, n, 0)?;
                assert_eq!(w.save()?, checkpoint);
                counts[3] += 1;
            }
            for (saved, pending) in [
                (&before, expected.events.as_slice()),
                (&checkpoint, &[][..]),
            ] {
                let view: Save = serde_json::from_slice(saved).map_err(|e| e.to_string())?;
                assert_eq!(view.version, n);
                assert_eq!(view.pending, pending);
                digest.update((saved.len() as u64).to_le_bytes());
                digest.update(saved);
            }
            max_memory = max_memory.max(expected.usage.memory);
        }
        assert!(!w.status(None)?.disabled);
        max_heap = max_heap.max(w.heap_usage()?.peak_reserved_bytes);
        assert!(max_heap > 0 && max_heap <= 512 << 20);
        let seconds = start.elapsed().as_secs_f64();
        durations.sort_unstable();
        let n = durations.len();
        Ok(json!({"user":user,"profile":w.isolation(),"commits":n,
            "hash":format!("{:x}",digest.finalize()),"seconds":seconds,
            "median_ns":durations[n/2],"p95_ns":durations[(n*95)/100],
            "peak_rust_heap_reservation":max_heap,
            "peak_guest_bytes":max_memory,"rejections":counts[0],"invalid":counts[1],
            "recoveries":counts[2],"replacements":counts[3]}))
    }
    fn fuel(&self) -> LangResult<u64> {
        let mut policy = self.policy.clone();
        policy.limits.call_fuel = 100;
        let mut w = self.start(4, &policy, None, 0)?;
        let clean = w.save()?;
        let groups = (self.calls / 80).max(1);
        for _ in 0..groups {
            for _ in 0..3 {
                let err = w
                    .propose("add", &json!([3]))
                    .err()
                    .ok_or("expected fuel exhaustion")?;
                assert!(err.contains("fuel"), "{err}");
                assert_eq!(w.save()?, clean);
            }
            assert!(w.status(None)?.disabled);
            w.recover(None)?;
            assert_eq!(w.save()?, clean);
        }
        Ok(3 * groups)
    }
}
fn main() -> LangResult<()> {
    let mut args = std::env::args_os().skip(1);
    let exe = PathBuf::from(
        args.next()
            .ok_or("worker_load ABSOLUTE_INK [CALLS_PER_USER]")?,
    );
    let calls = match args.next() {
        None => 1000,
        Some(n) => n
            .to_str()
            .and_then(|n| n.parse::<u64>().ok())
            .ok_or("invalid call count")?,
    };
    if !(1..=100_000).contains(&calls) || args.next().is_some() {
        return Err("choose 1 to 100000 calls per user".into());
    }
    let total = Quota {
        workers: 5,
        memory_bytes: 5 * (512 << 20),
        traffic_bytes: 8 << 30,
        exchanges: 4_000_000,
        ..Quota::default()
    };
    let per_user = Quota {
        workers: 1,
        memory_bytes: 512 << 20,
        traffic_bytes: 2 << 30,
        ..Quota::default()
    };
    let case = Case {
        exe,
        pool: WorkerPool::new(total, per_user)?,
        calls,
        archive: serde_json::to_vec(&packages::open(
            Path::new("examples/packages/counter"),
            None,
        )?)
        .map_err(|e| e.to_string())?,
        policy: serde_json::from_str(include_str!("packages/counter/host-policy.json"))
            .map_err(|e| e.to_string())?,
    };
    let start = Instant::now();
    let (traces, fuel) = thread::scope(|s| -> LangResult<_> {
        let f = s.spawn(|| case.fuel());
        let tasks: Vec<_> = (0..4)
            .map(|id| {
                s.spawn({
                    let case = &case;
                    move || case.trace(id)
                })
            })
            .collect();
        let results = tasks
            .into_iter()
            .map(|h| h.join().expect("trace panic"))
            .collect::<LangResult<Vec<_>>>()?;
        Ok((results, f.join().expect("fuel panic")?))
    })?;
    let remaining = case.pool.remaining(0)?.0;
    assert_eq!(remaining.workers, total.workers);
    assert_eq!(remaining.memory_bytes, total.memory_bytes);
    assert!(traces.iter().all(|v| v["hash"] == traces[0]["hash"]));
    println!(
        "{}",
        json!({"guest":sandbox::guest_digest(),"users":traces,"fuel_exhaustions":fuel,
        "seconds":start.elapsed().as_secs_f64(),"starts":total.starts-remaining.starts,
        "traffic_bytes": total.traffic_bytes-remaining.traffic_bytes,
        "exchanges":total.exchanges-remaining.exchanges})
    );
    Ok(())
}
