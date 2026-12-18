//! cargo run --release --locked --example generation_bench
//! Measure complete and incremental rebuilds on the same two-stage field.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{sync::atomic::AtomicBool, time::Instant};
use verified_language::generation::*;
fn main() {
    let side = 96;
    let region = Region {
        low: [0, 0, 0],
        high: [side - 1, side - 1, 0],
    };
    let halo = Region {
        low: [-1, -1, 0],
        high: [side, side, 0],
    };
    let mut a = Algorithms::default();
    a.trusted(1, "v1", |request| {
        let v = request.ports[0]
            .rows
            .first()
            .map(|r| r.words[0])
            .unwrap_or(request.seed);
        Ok(vec![Row {
            key: 0,
            words: vec![v ^ request.x.rotate_left(13) ^ request.y],
        }])
    });
    a.trusted(2, "v1", |request| {
        let v = request
            .ports
            .iter()
            .fold(0u32, |v, p| v.wrapping_add(p.rows[0].words[0]));
        Ok(vec![Row {
            key: 1,
            words: vec![v],
        }])
    });
    let mut hashes = vec![];
    for (mode, workers) in [
        ("full", 1),
        ("full", 4),
        ("incremental", 1),
        ("incremental", 4),
    ] {
        let mut field = Field::new(
            13,
            [0],
            vec![
                Stage {
                    layer: 1,
                    revision: "v1".into(),
                    inputs: vec![Tap {
                        layer: 0,
                        offset: [0; 3],
                    }],
                },
                Stage {
                    layer: 2,
                    revision: "v1".into(),
                    inputs: (-1..=1)
                        .flat_map(|x| {
                            (-1..=1).map(move |y| Tap {
                                layer: 1,
                                offset: [x, y, 0],
                            })
                        })
                        .collect(),
                },
            ],
            Limits::default(),
        )
        .unwrap();
        field.demand(&[(2, region)]).unwrap();
        let mut times = vec![];
        let mut hash = Sha256::new();
        let mut work = 0;
        let mut edits = 0;
        for sample in 0..22 {
            let at = Instant::now();
            field
                .write(
                    Address {
                        layer: 0,
                        cell: [42, 43, 0],
                    },
                    vec![Row {
                        key: 5,
                        words: vec![sample + 31],
                    }],
                )
                .unwrap();
            if mode == "full" {
                field.invalidate(1, halo).unwrap();
                field.invalidate(2, region).unwrap();
            }
            let mut job = field.start();
            let progress = job
                .advance(&field, &a, usize::MAX, workers, &AtomicBool::new(false))
                .unwrap();
            let delta = job.commit(&mut field).unwrap();
            let ns = at.elapsed().as_nanos();
            if sample > 0 {
                times.push(ns);
                work = progress.evaluated;
                edits = delta.len();
                assert_eq!(edits, 10);
            }
            // Complete collection digest for every sample is outside the timer.
            for (id, words) in field.generated() {
                hash.update(id.address.layer.to_le_bytes());
                for x in id.address.cell {
                    hash.update(x.to_le_bytes());
                }
                hash.update(id.key.to_le_bytes());
                for x in words {
                    hash.update(x.to_le_bytes());
                }
            }
        }
        times.sort();
        let digest = format!("{:x}", hash.finalize());
        println!(
            "{}",
            json!({"mode":mode,"workers":workers,"field":field.demanded(),"samples":times.len(),"median_ns":times[times.len()/2],"p95_ns":times[19],"evaluated":work,"changes":edits,"sha256":digest})
        );
        hashes.push(digest);
    }
    assert!(hashes.windows(2).all(|p| p[0] == p[1]));
}
