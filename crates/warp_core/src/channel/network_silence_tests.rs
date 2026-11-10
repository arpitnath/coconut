use std::fs;
use std::path::{Path, PathBuf};

const ALLOWED: &[&str] = &[
    "crates/remote_server/src/setup.rs",
    "crates/warpui_extras/src/secure_storage/linux.rs",
];

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name != "tests" && name != "target" {
                rust_sources(&path, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_warp_server_hosts_in_sources() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let needle = concat!("warp", ".dev");
    let mut files = Vec::new();
    rust_sources(&root.join("app"), &mut files);
    rust_sources(&root.join("crates"), &mut files);
    assert!(files.len() > 100);

    let offenders: Vec<String> = files
        .iter()
        .filter_map(|path| {
            let relative = path
                .strip_prefix(&root)
                .ok()?
                .to_string_lossy()
                .into_owned();
            let text = fs::read_to_string(path).ok()?;
            (text.contains(needle) && !ALLOWED.contains(&relative.as_str())).then_some(relative)
        })
        .collect();
    assert!(offenders.is_empty(), "{needle} found in {offenders:?}");
}
