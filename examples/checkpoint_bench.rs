//! Compare recomputation with durable restart. Admission and storage I/O are
//! outside all intervals. Serial execution throughout, median after warmup.
use serde_json::json;
use std::{path::Path, sync::atomic::AtomicBool, time::Instant};
use verified_language::{generation::*, packages, sandbox::Policy, LangResult};

const CAP: usize = 64 << 20;
fn main() -> LangResult<()> {
    let package = std::env::args().nth(1).as_deref() == Some("--metered");
    let mut algorithms = Algorithms::default();
    let (revision, side, samples) = if package {
        let archive =
            serde_json::to_vec(&packages::open(Path::new("examples/packages/fill"), None)?)
                .map_err(|e| e.to_string())?;
        let policy: Policy =
            serde_json::from_str(include_str!("../examples/packages/fill/host-policy.json"))
                .map_err(|e| e.to_string())?;
        (
            algorithms.package(1, &archive, policy, "generate", 1)?,
            8,
            5,
        )
    } else {
        algorithms.trusted(1, "v1", |r| {
            Ok(vec![Row {
                key: 1,
                words: vec![r.seed ^ r.x.rotate_left(13) ^ r.y],
            }])
        });
        algorithms.trusted(2, "v1", |r| {
            let sum = r
                .ports
                .iter()
                .fold(0u32, |v, p| v.wrapping_add(p.rows[0].words[0]));
            Ok(vec![Row {
                key: 2,
                words: vec![sum],
            }])
        });
        ("v1".into(), 96, 21)
    };
    let mut stages = vec![Stage {
        layer: 1,
        revision,
        inputs: vec![Tap {
            layer: 0,
            offset: [0; 3],
        }],
    }];
    if !package {
        stages.push(Stage {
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
        });
    }
    let init = || -> LangResult<Field> {
        let mut f = Field::new(42, [0], stages.clone(), Limits::default())?;
        f.demand(&[(
            stages.len() as u32,
            Region {
                low: [0; 3],
                high: [side - 1, side - 1, 0],
            },
        )])?;
        Ok(f)
    };
    let stop = AtomicBool::new(false);
    let mut full = vec![];
    let mut encode = vec![];
    let mut restore = vec![];
    let mut resumed = vec![];
    let mut digest = String::new();
    let mut size = 0;
    let n = init()?.demanded();
    let partial = n * 3 / 4;
    for i in 0..=samples {
        let t = Instant::now();
        let mut pristine = init()?;
        let mut work = pristine.start();
        let expected = work.advance(&pristine, &algorithms, usize::MAX, 1, &stop)?;
        let delta = work.commit(&mut pristine)?;
        let full_ns = t.elapsed().as_nanos();
        let field = init()?;
        let mut job = field.start();
        let progress = job.advance(&field, &algorithms, partial, 1, &stop)?;
        assert_eq!(progress.evaluated, partial);
        let t = Instant::now();
        let p = job.checkpoint(&field, CAP)?;
        let encode_ns = t.elapsed().as_nanos();
        drop(job);
        drop(field);
        let t = Instant::now();
        let (mut field, mut job) =
            Job::resume(&p.bytes, &p.sha256, CAP, Limits::default(), &algorithms)?;
        let load_ns = t.elapsed().as_nanos();
        let actual = job.advance(&field, &algorithms, usize::MAX, 1, &stop)?;
        let result = job.commit(&mut field)?;
        let resumed_ns = t.elapsed().as_nanos();
        assert_eq!(actual, expected);
        assert_eq!(result, delta);
        let final_digest = field.start().checkpoint(&field, CAP)?.sha256;
        assert_eq!(
            pristine.start().checkpoint(&pristine, CAP)?.sha256,
            final_digest
        );
        if i == 0 {
            size = p.bytes.len();
            digest = final_digest.iter().map(|b| format!("{b:02x}")).collect();
        } else {
            assert_eq!(size, p.bytes.len());
            full.push(full_ns);
            encode.push(encode_ns);
            restore.push(load_ns);
            resumed.push(resumed_ns);
        }
    }
    let median = |mut ns: Vec<u128>| {
        ns.sort_unstable();
        ns[ns.len() / 2]
    };
    println!(
        "{}",
        json!({"metered":package,"samples":samples,"cells":n,"remaining":n-partial,"bytes":size,"rebuild_ns":median(full),"checkpoint_ns":median(encode),"restore_ns":median(restore),"restore_and_finish_ns":median(resumed),"digest":digest})
    );
    Ok(())
}
