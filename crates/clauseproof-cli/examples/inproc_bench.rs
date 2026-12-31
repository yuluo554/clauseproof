//! In-process benchmark driver (JSON line on stdout).
//! Modes:
//!   --mode inproc --n N --input <subject.json> --basis <basis.json> --slug <slug>
//!       (same work as check --json: read + parse + evaluate + report + JSON render, no printing)
//!   --mode pure   --n N --input <subject.json> --basis <basis.json> --slug <slug>
use std::time::Instant;

fn measure<F: FnMut()>(n: usize, mut f: F) -> (f64, f64, f64) {
    f();
    let mut ts: Vec<f64> = Vec::with_capacity(n);
    for _ in 0..n {
        let t0 = Instant::now();
        f();
        ts.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = ts[n / 2];
    let min = ts[0];
    let p90 = ts[((n * 9) / 10).min(n - 1)];
    (median, min, p90)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = "pure".to_string();
    let mut n = 10usize;
    let mut input = String::new();
    let mut basis = String::new();
    let mut slug = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                mode = args.get(i).cloned().unwrap_or_default();
            }
            "--n" => {
                i += 1;
                n = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(10);
            }
            "--input" => {
                i += 1;
                input = args.get(i).cloned().unwrap_or_default();
            }
            "--basis" => {
                i += 1;
                basis = args.get(i).cloned().unwrap_or_default();
            }
            "--slug" => {
                i += 1;
                slug = args.get(i).cloned().unwrap_or_default();
            }
            _ => {}
        }
        i += 1;
    }
    if n == 0 {
        n = 1;
    }
    let (median_ms, min_ms, p90_ms) = if mode == "pure" {
        let subject = organ_core::io::read_json(&input).expect("read subject");
        let cbasis = clauseproof_core::basis::Basis::from_json(&basis).expect("read basis");
        let registry = clauseproof_organs::registry::load();
        let pack = registry.get(&slug).expect("get pack");
        measure(n, || {
            let _ = std::hint::black_box((pack.evaluate)(&subject, &cbasis).expect("evaluate"));
        })
    } else {
        measure(n, || {
            let subject = organ_core::io::read_json(&input).expect("read subject");
            let cbasis = clauseproof_core::basis::Basis::from_json(&basis).expect("read basis");
            let registry = clauseproof_organs::registry::load();
            let pack = registry.get(&slug).expect("get pack");
            let records = (pack.evaluate)(&subject, &cbasis).expect("evaluate");
            let report = organ_core::ledger::Report::clauseproof(
                "clauseproof",
                &pack.slug,
                &pack.version,
                &organ_core::io::subject_label(&input),
                records,
            )
            .expect("report");
            let _ = std::hint::black_box(report.json_text());
        })
    };
    println!(
        "{{\"mode\":\"{}\",\"n\":{},\"median_ms\":{:.4},\"min_ms\":{:.4},\"p90_ms\":{:.4}}}",
        mode, n, median_ms, min_ms, p90_ms
    );
}
