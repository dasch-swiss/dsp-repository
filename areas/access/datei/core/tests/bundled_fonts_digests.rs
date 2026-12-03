//! The bundled font files match their README: every `.woff2` under
//! `resources/fonts/` has a complete row whose SHA-256 is the file's and whose
//! licence file is there, and every row names a file that is there. A
//! licence file is an SIL Open Font License 1.1 text whose header (the
//! copyright lines above the licence itself) reserves no font name: a
//! reserved name would forbid serving the converted woff2 under it.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

/// `file → (SHA-256, licence cell)` from the README table, for each row whose
/// first cell is a backticked `.woff2` name; every cell of such a row is filled.
fn readme_rows(readme: &str) -> BTreeMap<String, (String, String)> {
    let mut rows = BTreeMap::new();
    for line in readme.lines() {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let [_, file, digest, source, source_digest, version, licence, _] = cells.as_slice() else {
            continue;
        };
        let Some(file) = file.strip_prefix('`').and_then(|f| f.strip_suffix('`')) else {
            continue;
        };
        if !file.ends_with(".woff2") {
            continue;
        }
        assert!(
            [*digest, *source, *source_digest, *version, *licence]
                .iter()
                .all(|c| !c.is_empty()),
            "README row {file} has an empty cell"
        );
        let digest = digest.trim_matches('`').to_owned();
        assert!(
            rows.insert(file.to_owned(), (digest, licence.to_string())).is_none(),
            "README lists {file} twice"
        );
    }
    rows
}

#[test]
fn every_bundled_font_file_matches_its_readme_row() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/fonts");
    let rows = readme_rows(&fs::read_to_string(dir.join("README.md")).unwrap());

    let mut files = BTreeMap::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "woff2") {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            let digest = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
            files.insert(name, digest);
        }
    }

    assert!(!files.is_empty(), "no .woff2 file under {}", dir.display());
    for (name, digest) in &files {
        let (row, licence) = rows.get(name).unwrap_or_else(|| panic!("{name} has no README row"));
        assert_eq!(row, digest, "{name}: README SHA-256 differs from the file's");
        let licence_file = licence
            .split('`')
            .nth(1)
            .unwrap_or_else(|| panic!("{name}: licence cell names no file"));
        let licence_text = fs::read_to_string(dir.join(licence_file))
            .unwrap_or_else(|e| panic!("{name}: licence file {licence_file}: {e}"));
        let (header, _) = licence_text
            .split_once("SIL OPEN FONT LICENSE Version 1.1")
            .unwrap_or_else(|| panic!("{licence_file} is not the SIL Open Font License 1.1"));
        assert!(
            header.contains("licensed under the SIL Open Font License, Version 1.1"),
            "{licence_file} does not license the font under the OFL 1.1"
        );
        assert!(!header.contains("Reserved Font Name"), "{licence_file} reserves a font name");
    }
    for name in rows.keys() {
        assert!(files.contains_key(name), "README row {name} names no file");
    }
}
