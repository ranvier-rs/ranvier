//! Journals that a version has written, in `formats/`. As long as the format of the
//! store is the same, every later version reads them, and does next what the one that
//! wrote them would have done: that a text can still be read is not enough.
//!
//! The file of a version is written once, with its code, and never again:
//! `RANVIER_WRITE_FORMAT=0.61.0 cargo test -p ranvier --lib journals_of_versions`.

use crate::machine::explore::written;
use std::path::Path;

#[test]
fn jrn_008_the_journals_of_versions_before() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("formats");
    if let Ok(version) = std::env::var("RANVIER_WRITE_FORMAT") {
        let file = directory.join(format!("{version}.jsonl"));
        assert!(!file.exists(), "what a version has written does not change");
        std::fs::write(file, written::write()).unwrap();
    }
    let mut read = 0;
    for file in std::fs::read_dir(directory).unwrap() {
        let file = file.unwrap().path();
        let text = std::fs::read_to_string(&file).unwrap();
        read += written::read(&text, &file.display().to_string());
    }
    assert!(read > 1000, "only {read} moves");
}
