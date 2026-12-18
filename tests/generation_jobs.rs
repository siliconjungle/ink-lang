use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use verified_language::generation::*;

fn address(layer: u32, x: i32) -> Address {
    Address {
        layer,
        cell: [x, 0, 0],
    }
}
fn row(value: u32) -> Row {
    Row {
        key: 11,
        words: vec![value],
    }
}
fn window(lo: i32, hi: i32) -> Region {
    Region {
        low: [lo, 0, 0],
        high: [hi, 0, 0],
    }
}
fn stage(layer: u32, inputs: &[(u32, i32)]) -> Stage {
    Stage {
        layer,
        revision: "v1".into(),
        inputs: inputs
            .iter()
            .map(|&(layer, x)| Tap {
                layer,
                offset: [x, 0, 0],
            })
            .collect(),
    }
}
fn graph() -> Field {
    let mut field = Field::new(
        23,
        [0],
        vec![stage(1, &[(0, 0)]), stage(2, &[(1, -1), (1, 0), (1, 1)])],
        Limits::default(),
    )
    .unwrap();
    field.demand(&[(2, window(0, 63))]).unwrap();
    field
}
fn algorithms() -> Algorithms {
    let mut a = Algorithms::default();
    a.trusted(1, "v1", |r| {
        let authored = r.ports[0].rows;
        let value = authored.first().map(|x| x.words[0]).unwrap_or(r.x);
        Ok(if value % 7 == 0 {
            vec![]
        } else {
            vec![row(value % 100)]
        })
    });
    a.trusted(2, "v1", |r| {
        let value = r
            .ports
            .iter()
            .flat_map(|p| p.rows)
            .map(|r| r.words[0])
            .sum();
        Ok(vec![row(value)])
    });
    a
}
fn complete(field: &mut Field, a: &Algorithms, n: usize) -> (Progress, Vec<Delta>) {
    let mut job = field.start();
    let progress = job
        .advance(field, a, usize::MAX, n, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(progress.status, Status::Complete);
    (progress, job.commit(field).unwrap())
}
fn values(field: &Field) -> BTreeMap<Identity, Vec<u32>> {
    field
        .generated()
        .map(|(key, words)| (key, words.to_vec()))
        .collect()
}

#[test]
fn halo_edges_sparse_changes_and_early_stop() {
    let mut g = graph();
    let a = algorithms();
    assert_eq!(g.demanded(), 130);
    assert_eq!(complete(&mut g, &a, 1).0.evaluated, 130);
    assert_eq!(g.pending(), 0);
    assert!(g.write(address(0, -1), vec![row(11)]).unwrap());
    assert_eq!(g.pending(), 1);
    let (p, edits) = complete(&mut g, &a, 4);
    assert_eq!((p.evaluated, edits.len()), (2, 2));
    assert_eq!(edits[1].id.address, address(2, 0));
    assert!(!g.write(address(0, -1), vec![row(11)]).unwrap());
    assert_eq!(g.pending(), 0);
    g.write(address(0, -1), vec![row(111)]).unwrap();
    let (p, edits) = complete(&mut g, &a, 1);
    assert_eq!(p.evaluated, 1);
    assert!(edits.is_empty());
    g.invalidate(1, window(1, 4)).unwrap();
    assert_eq!(complete(&mut g, &a, 1).0.evaluated, 4);
    let evicted = g.demand(&[(2, window(1, 64))]).unwrap();
    assert_eq!(evicted.len(), 2);
    assert_eq!(complete(&mut g, &a, 1).0.evaluated, 2);
    let after = values(&g);
    g.demand(&[]).unwrap();
    assert!(values(&g).is_empty());
    g.demand(&[(2, window(1, 64))]).unwrap();
    complete(&mut g, &a, 3);
    assert_eq!(values(&g), after);
}

#[test]
fn parallel_slices_cancel_resume_and_stale_writer() {
    let mut one = graph();
    let mut many = graph();
    let a = algorithms();
    let (_, baseline) = complete(&mut one, &a, 1);
    let cancel = AtomicBool::new(false);
    let mut job = many.start();
    let p = job.advance(&many, &a, 32, 3, &cancel).unwrap();
    assert_eq!(p.evaluated, 32);
    assert_eq!(p.status, Status::Pending);
    assert_eq!(many.generated().count(), 0);
    cancel.store(true, Ordering::Release);
    let p = job.advance(&many, &a, 11, 2, &cancel).unwrap();
    assert_eq!(p.status, Status::Cancelled);
    assert_eq!(p.evaluated, 32);
    cancel.store(false, Ordering::Release);
    let stale = many.start();
    while job.advance(&many, &a, 7, 4, &cancel).unwrap().status == Status::Pending {}
    assert_eq!(job.commit(&mut many).unwrap(), baseline);
    assert!(stale.commit(&mut many).unwrap_err().contains("stale"));
    assert_eq!(values(&one), values(&many));
    let mut stale = many.start();
    many.write(address(0, 1), vec![row(14)]).unwrap();
    assert!(stale.advance(&many, &a, 4, 2, &cancel).is_err());
    assert!(many.start().commit(&mut many).is_err());
    assert_eq!(values(&one), values(&many));
}

#[test]
fn random_edits_equal_full_rebuild_and_deltas_reconstruct_collections() {
    let mut g = graph();
    let a = algorithms();
    let mut maintained = BTreeMap::new();
    let mut seed = 0x4567u32;
    for i in 0..80 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = (seed % 71) as i32 - 3;
        g.write(
            address(0, x),
            if i % 4 == 0 {
                vec![]
            } else {
                vec![row(seed >> 8)]
            },
        )
        .unwrap();
        let (p, edits) = complete(&mut g, &a, 1 + (i % 4));
        if i > 0 {
            assert!(p.evaluated <= 4);
        }
        for Delta { id, value } in edits {
            if let Some(value) = value {
                maintained.insert(id, value);
            } else {
                assert!(maintained.remove(&id).is_some());
            }
        }
        assert_eq!(values(&g), maintained);
        g.invalidate(1, window(-1, 64)).unwrap();
        g.invalidate(2, window(0, 63)).unwrap();
        assert!(complete(&mut g, &a, 1).1.is_empty());
        assert_eq!(values(&g), maintained);
    }
}

#[test]
fn budget_validation_and_malformed_results_do_not_publish() {
    let mut config = Limits::default();
    config.cells = 5;
    config.words_per_cell = 1;
    let mut g = Field::new(
        0,
        [0],
        vec![stage(1, &[(0, 0)]), stage(2, &[(1, 1)])],
        config,
    )
    .unwrap();
    assert!(Field::new(0, [], vec![stage(1, &[(1, 0)])], config).is_err());
    assert!(g.demand(&[(2, window(0, 2))]).is_err());
    assert!(g.demand(&[(2, window(i32::MAX, i32::MAX))]).is_err());
    assert!(g.demand(&[(2, window(i32::MIN, i32::MAX))]).is_err());
    assert_eq!(g.demanded(), 0);
    g.demand(&[(1, window(0, 2))]).unwrap();
    assert!(g.write(address(1, 0), vec![row(3)]).is_err());
    assert!(g.write(address(0, 0), vec![row(1), row(1)]).is_err());
    let mut a = algorithms();
    complete(&mut g, &a, 2);
    let before = values(&g);
    g.revise(1, "v2".into()).unwrap();
    let mut job = g.start();
    let cancel = AtomicBool::new(false);
    assert!(job
        .advance(&g, &a, 4, 1, &cancel)
        .unwrap_err()
        .contains("revision"));
    a.trusted(1, "v2", |_| {
        Ok(vec![
            Row {
                key: 1,
                words: vec![],
            },
            Row {
                key: 1,
                words: vec![],
            },
        ])
    });
    assert!(job
        .advance(&g, &a, 4, 2, &cancel)
        .unwrap_err()
        .contains("duplicate"));
    a.trusted(1, "v2", |_| {
        Ok(vec![Row {
            key: 0,
            words: vec![0, 1],
        }])
    });
    assert!(job
        .advance(&g, &a, 4, 1, &cancel)
        .unwrap_err()
        .contains("word limit"));
    assert_eq!(values(&g), before);
    assert!(job.commit(&mut g).is_err());
}

#[cfg(ink_bundled_guest)]
#[test]
fn restricted_pure_package_cannot_change_coordinates_and_preserves_authored_inputs() {
    use verified_language::{packages, sandbox::Policy};
    let bytes = serde_json::to_vec(
        &packages::open(std::path::Path::new("examples/packages/fill"), None).unwrap(),
    )
    .unwrap();
    let mut a = Algorithms::default();
    let policy: Policy =
        serde_json::from_str(include_str!("../examples/packages/fill/host-policy.json")).unwrap();
    let rev = a.package(1, &bytes, policy, "generate", 2).unwrap();
    let mut s = stage(1, &[(0, 0)]);
    s.revision = rev;
    let mut g = Field::new(9, [0], vec![s], Limits::default()).unwrap();
    g.demand(&[(1, window(-2, 2))]).unwrap();
    g.write(address(0, 1), vec![row(77)]).unwrap();
    let mut job = g.start();
    let stop = AtomicBool::new(false);
    assert_eq!(job.advance(&g, &a, 3, 2, &stop).unwrap().evaluated, 3);
    let pause = job.checkpoint(&g, CAP).unwrap();
    drop(a);
    drop(job);
    drop(g);
    // Re-authorize against current policy. No worker state crosses the boundary.
    let mut a = Algorithms::default();
    let policy: Policy =
        serde_json::from_str(include_str!("../examples/packages/fill/host-policy.json")).unwrap();
    a.package(1, &bytes, policy, "generate", 1).unwrap();
    let (mut g, mut job) = restart(&pause, &a);
    assert_eq!(
        job.advance(&g, &a, 2, 1, &stop).unwrap().status,
        Status::Complete
    );
    assert_eq!(job.commit(&mut g).unwrap().len(), 5);
    assert_eq!(g.rows(address(1, 1)), &[row(77)]);
    assert!(g.rows(address(1, -1))[0].words[0] < 4);
    let earlier = values(&g);
    g.invalidate(0, window(-2, 2)).unwrap();
    assert_eq!(complete(&mut g, &a, 1).0.changed, 0);
    assert_eq!(earlier, values(&g));
}

const CAP: usize = 1 << 20;
fn restart(p: &Checkpoint, a: &Algorithms) -> (Field, Job) {
    let (field, job) = Job::resume(&p.bytes, &p.sha256, CAP, Limits::default(), a).unwrap();
    let encoded = job.checkpoint(&field, CAP).unwrap();
    assert_eq!(encoded.bytes, p.bytes);
    assert_eq!(encoded.sha256, p.sha256);
    (field, job)
}

#[test]
fn every_pause_point_and_edit_reconstruct_the_exact_frontier() {
    let a = algorithms();
    let no = AtomicBool::new(false);
    let mut baseline = graph();
    let (work, changes) = complete(&mut baseline, &a, 1);
    let mut g = graph();
    for budget in 0..=work.evaluated {
        let mut j = g.start();
        let before = j.advance(&g, &a, budget, 1, &no).unwrap();
        let saved = j.checkpoint(&g, CAP).unwrap();
        let (mut field, mut restored) = restart(&saved, &a);
        assert!(values(&field).is_empty());
        assert_eq!(restored.advance(&field, &a, 0, 2, &no).unwrap(), before);
        assert_eq!(
            restored.advance(&field, &a, usize::MAX, 4, &no).unwrap(),
            work
        );
        assert_eq!(restored.commit(&mut field).unwrap(), changes);
        assert_eq!(values(&field), values(&baseline));
        assert!(j.commit(&mut field).is_err());
    }
    complete(&mut g, &a, 1);
    for cycle in 1..=24 {
        // Some rows disappear, others compare equal. Queue propagation
        // changes between stages and a pause never publishes either kind.
        for x in 0..11 {
            let new = vec![row((x * cycle) as u32)];
            g.write(address(0, x), new.clone()).unwrap();
            baseline.write(address(0, x), new).unwrap();
        }
        let visible = values(&g);
        let (expected, delta) = complete(&mut baseline, &a, 1);
        let mut j = g.start();
        loop {
            let progress = j.advance(&g, &a, 3, 4, &no).unwrap();
            (g, j) = restart(&j.checkpoint(&g, CAP).unwrap(), &a);
            assert_eq!(values(&g), visible);
            if progress.status == Status::Complete {
                assert_eq!(progress, expected);
                break;
            }
        }
        assert_eq!(j.commit(&mut g).unwrap(), delta);
        assert_eq!(values(&g), values(&baseline));
    }
}

#[test]
fn checkpoint_requires_external_pin_fresh_algorithms_and_host_limits() {
    use sha2::{Digest, Sha256};
    let mut g = graph();
    g.write(address(0, -1), vec![row(41)]).unwrap();
    let a = algorithms();
    let mut j = g.start();
    j.advance(&g, &a, 90, 2, &AtomicBool::new(false)).unwrap();
    let p = j.checkpoint(&g, CAP).unwrap();
    let n = p.bytes.len();
    assert!(j.checkpoint(&g, n - 1).is_err());
    assert_eq!(j.checkpoint(&g, n).unwrap().sha256, p.sha256);
    assert!(Job::resume(&p.bytes, &p.sha256, n - 1, Limits::default(), &a).is_err());
    assert!(Job::resume(&p.bytes, &[0; 32], CAP, Limits::default(), &a).is_err());
    let mut wrong = algorithms();
    wrong.trusted(1, "v2", |_| panic!("restore must not run generators"));
    assert!(Job::resume(&p.bytes, &p.sha256, CAP, Limits::default(), &wrong).is_err());
    assert!(Job::resume(
        &p.bytes,
        &p.sha256,
        CAP,
        Limits::default(),
        &Algorithms::default()
    )
    .is_err());
    for limits in [
        Limits {
            cells: 129,
            ..Limits::default()
        },
        Limits {
            input_cells: 0,
            ..Limits::default()
        },
        Limits {
            words_per_cell: 0,
            ..Limits::default()
        },
        Limits {
            rows_per_cell: 0,
            ..Limits::default()
        },
    ] {
        assert!(Job::resume(&p.bytes, &p.sha256, CAP, limits, &a).is_err());
    }
    // Even with a matching digest the format, ordering and lengths must hold.
    let bad = |bytes: &[u8]| {
        assert!(Job::resume(
            bytes,
            &Sha256::digest(bytes).into(),
            CAP,
            Limits::default(),
            &a
        )
        .is_err())
    };
    for end in (0..n).step_by(53).chain([n - 1]) {
        bad(&p.bytes[..end]);
    }
    let mut corrupt = p.bytes.clone();
    corrupt.push(0);
    bad(&corrupt);
    let mut corrupt = p.bytes.clone();
    corrupt[7] = 0xff;
    bad(&corrupt);
    let mut corrupt = p.bytes.clone();
    corrupt[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    bad(&corrupt);
    g.invalidate(1, window(0, 1)).unwrap();
    assert!(j.checkpoint(&g, CAP).is_err());
}

#[test]
fn resume_in_a_new_process() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    const PIN: &str = "INK_TEST_CHILD_GENERATION_PIN";
    let a = algorithms();
    let no = AtomicBool::new(false);
    if let Ok(pin) = std::env::var(PIN) {
        let sha256: [u8; 32] = serde_json::from_str(&pin).unwrap();
        let mut bytes = vec![];
        std::io::stdin()
            .take(CAP as u64)
            .read_to_end(&mut bytes)
            .unwrap();
        let (mut field, mut job) =
            Job::resume(&bytes, &sha256, CAP, Limits::default(), &a).unwrap();
        assert_eq!(job.advance(&field, &a, 0, 4, &no).unwrap().evaluated, 68);
        let mut pristine = graph();
        let (work, delta) = complete(&mut pristine, &a, 1);
        assert_eq!(job.advance(&field, &a, usize::MAX, 4, &no).unwrap(), work);
        assert_eq!(job.commit(&mut field).unwrap(), delta);
        println!("child resumed {} evaluations", work.evaluated - 68);
        return;
    }
    let g = graph();
    let mut j = g.start();
    j.advance(&g, &a, 68, 1, &no).unwrap();
    let p = j.checkpoint(&g, CAP).unwrap();
    drop(j);
    drop(g);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "resume_in_a_new_process", "--show-output"])
        .env(PIN, serde_json::to_string(&p.sha256).unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&p.bytes).unwrap();
    let out = child.wait_with_output().unwrap();
    let report = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && report.contains("child resumed 62 evaluations"),
        "{report}"
    );
}

#[test]
fn checked_frontier_skips_completed_work_and_rejects_forged_progress() {
    use sha2::{Digest, Sha256};
    use std::sync::{atomic::AtomicUsize, Arc};
    let count = Arc::new(AtomicUsize::new(0));
    let mut a = Algorithms::default();
    let calls = count.clone();
    a.trusted(3, "v1", move |r| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(vec![row(r.x)])
    });
    let mut field = Field::new(37, [], vec![stage(3, &[])], Limits::default()).unwrap();
    field.demand(&[(3, window(0, 8))]).unwrap();
    let mut j = field.start();
    let cancel = AtomicBool::new(false);
    j.advance(&field, &a, 5, 1, &cancel).unwrap();
    cancel.store(true, Ordering::Release);
    assert_eq!(
        j.advance(&field, &a, 5, 1, &cancel).unwrap().status,
        Status::Cancelled
    );
    let p = j.checkpoint(&field, CAP).unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 5);
    // Golden v1 header + seed + empty source list + one stage with 2 bytes
    // of revision and no taps + empty input list.
    assert_eq!(&p.bytes[..8], b"INKGEN\0\x01");
    assert_eq!(&p.bytes[38..42], &5u32.to_le_bytes());
    for forged in [0u32, 4, 10, u32::MAX] {
        let mut data = p.bytes.clone();
        data[38..42].copy_from_slice(&forged.to_le_bytes());
        let checksum = Sha256::digest(&data).into();
        assert!(Job::resume(&data, &checksum, CAP, Limits::default(), &a).is_err());
    }
    let (mut field, mut job) = restart(&p, &a);
    assert_eq!(count.load(Ordering::Relaxed), 5);
    cancel.store(false, Ordering::Release);
    assert_eq!(
        job.advance(&field, &a, 4, 1, &cancel).unwrap().status,
        Status::Complete
    );
    assert_eq!(count.load(Ordering::Relaxed), 9);
    assert_eq!(job.commit(&mut field).unwrap().len(), 9);
}

#[cfg(ink_bundled_guest)]
#[path = "support/generation_cli.rs"]
mod cli;
