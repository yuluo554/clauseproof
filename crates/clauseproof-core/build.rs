use std::fmt::Write as _;
use std::path::Path;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let packs = Path::new(&manifest).join("../../src/clauseproof/packs");
    let mut files: Vec<(String, String)> = Vec::new();
    collect(&packs, &mut files);
    files.sort();
    let mut out = String::new();
    out.push_str("pub static FILES: &[(&str, &str, &str)] = &[\n");
    for (organ, name) in &files {
        // relative path from repo root; embed with compile-time absolute include
        let rel = format!("../../src/clauseproof/packs/{}/data/{}", organ, name);
        writeln!(
            out,
            "    (\"{}\", \"{}\", include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{}\") )),",
            organ, name, rel
        )
        .unwrap();
    }
    out.push_str("];\n");
    out.push_str(&format!("pub const FILE_COUNT: usize = {};\n", files.len()));
    let out_dir = std::env::var("OUT_DIR").unwrap();
    std::fs::write(Path::new(&out_dir).join("data_index.rs"), out).unwrap();
    println!("cargo:rerun-if-changed={}", packs.display());
    println!("cargo:rerun-if-changed=build.rs");
}

fn collect(dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("data") {
                let organ = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                if let Ok(inner) = std::fs::read_dir(&path) {
                    for f in inner.flatten() {
                        let p = f.path();
                        if p.extension().and_then(|e| e.to_str()) == Some("json") {
                            let name = p.file_name().and_then(|n| n.to_str()).unwrap().to_string();
                            out.push((organ.clone(), name));
                        }
                    }
                }
            } else {
                collect(&path, out);
            }
        }
    }
}
