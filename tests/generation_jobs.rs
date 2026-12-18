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
    assert_eq!(complete(&mut g, &a, 2).1.len(), 5);
    assert_eq!(g.rows(address(1, 1)), &[row(77)]);
    assert!(g.rows(address(1, -1))[0].words[0] < 4);
    let earlier = values(&g);
    g.invalidate(0, window(-2, 2)).unwrap();
    assert_eq!(complete(&mut g, &a, 1).0.changed, 0);
    assert_eq!(earlier, values(&g));
}
