//! Builds in the translation files of the interface (`web/src/locales`):
//! RustNVR names the Home Assistant entities from them, in its own language
//! (`src/texts.rs`). A new language file is picked up at the next build.

use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by cargo");
    let dir = PathBuf::from(manifest).join("../../web/src/locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (the translation files of the interface are built into RustNVR)",
            dir.display()
        )
    });
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let code = name.strip_suffix(".json")?.to_owned();
            Some((code, e.path().canonicalize().ok()?))
        })
        .collect();
    files.sort();
    let mut out = String::from(
        "/// Translation files of the interface built in: (code, JSON text).\n\
         pub(crate) const LOCALES: &[(&str, &str)] = &[\n",
    );
    for (code, path) in &files {
        let path = path.to_str().expect("translation file paths are UTF-8");
        let _ = writeln!(out, "    ({code:?}, include_str!({path:?})),");
    }
    out.push_str("];\n");
    let target = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is set by cargo"))
        .join("locales.rs");
    std::fs::write(&target, out).expect("cannot write locales.rs");
}
