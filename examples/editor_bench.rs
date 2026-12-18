//! cargo run --locked --release --example editor_bench
//! Alternate a new session and an existing one on exactly the same random edit.
use serde_json::json;
use std::{path::Path, time::Instant};
use verified_language::development::live::{Live, Overlays};

fn main() {
    let root = Path::new("main.ink");
    let mut text = String::from("module Editor;\n");
    let mut files = Overlays::default();
    let library = |i, value| {
        format!("module Library{i}; fn bound(x:u32)->u32{{let cap:u32={value}; return choose(x>cap,cap,x);}} fn sum(xs:List<u32>)->u32{{var total:u32=0; for x in xs {{total=total+bound(x);}} return total;}}")
    };
    let n = 256;
    for i in 0..n {
        let file = format!("lib{i}.ink");
        text.push_str(&format!("import \"{file}\" as lib{i};\n"));
        files.documents.insert(file.into(), library(i, 10));
    }
    text.push_str("fn preview(x:u32)->u32{return lib0.bound(x);}");
    files.documents.insert(root.to_owned(), text);
    let mut session = Live::default();
    session.reload(root, &files, false).unwrap();
    let mut samples = [Vec::new(), Vec::new()];
    for i in 0..21 {
        let changed = (i * 73) % n;
        files
            .documents
            .insert(format!("lib{changed}.ink").into(), library(changed, 20 + i));
        let mut checks = vec![];
        for j in [i % 2, 1 - i % 2] {
            let mut fresh = Live::default();
            let editor = if j == 0 { &mut fresh } else { &mut session };
            let start = Instant::now();
            let result = editor.reload(root, &files, false).unwrap();
            samples[j].push(start.elapsed().as_micros());
            checks.push(result["identity"].clone());
            assert_eq!(editor.stats().parsed, if j == 0 { n + 1 } else { 1 });
            assert_eq!(
                editor.stats().reused_bodies,
                if j == 0 { 0 } else { 2 * n - 1 }
            );
            assert_eq!(
                editor.stats().inferred_bodies,
                if j == 0 { 2 * n + 1 } else { 2 }
            );
        }
        assert_eq!(checks[0], checks[1]);
    }
    for (label, mut times) in ["cold", "edit"].into_iter().zip(samples) {
        times.sort();
        println!(
            "{}",
            json!({"mode":label,"files":n+1,"samples":times.len(),"median_us":times[10],"p95_us":times[19],"changed":1,"parsed":if label=="cold"{n+1}else{1},
                "inferred_bodies":if label=="cold"{2*n+1}else{2}, "reused_bodies":if label=="cold"{0}else{2*n-1}})
        );
    }
}
