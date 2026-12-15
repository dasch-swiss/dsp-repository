//! A DaTEI project laid out as the VRE bridge writes it into `media`'s subtree (`media/CONTEXT.md`,
//! *Stand-in directory*): `<root>/<shortcode>/.ready` naming one generation, which holds the
//! edition's files under flat stored names, `file-manifest.json` mapping each logical path to its
//! stored name, `file-layout.xml` and `datei.toml`. `testonly`: for access-server's tests and the
//! `just datei-fixture` recipe.

use std::fs;
use std::path::Path;

use datei_ports::{DateiFiles, FileSource, LogicalPath, Shortcode};
use datei_ports_fake::{FakeDateiFiles, FakeProject};
use shared_stand_in::{Generation, Provenance, ReadyToken};

/// A generation's name for [`write_project`].
pub const GENERATION: &str = "20261201T000000Z-0d5e1a7b";

/// The reproduction fixture with `configuration` as its `datei.toml`, and its files' logical
/// paths.
pub fn fixture(configuration: impl Into<Vec<u8>>) -> (FakeProject, Vec<LogicalPath>) {
    let mut project = datei_store_build_testing::builder_where(|_| true);
    project.configuration(configuration);
    (project.build(), datei_store_build_testing::logical_paths())
}

/// `project`'s files, as the port serves them.
pub fn source_of(project: FakeProject) -> Box<dyn FileSource> {
    let shortcode: Shortcode = "0000".parse().expect("a shortcode");
    let files = FakeDateiFiles::new();
    files.put(shortcode.clone(), project);
    files.project(&shortcode).expect("the project put")
}

/// Writes `source`'s layout, configuration and the files at `paths` as `shortcode`'s generation
/// `generation` below `root`, each file under the stored name `f<n>.bin`, and last the Ready token
/// naming it, by a rename as the bridge writes it, so a poll never reads half a token.
///
/// # Panics
///
/// When `generation` is not a generation's name, or a file cannot be read from `source` or written
/// below `root`.
pub fn write_project(root: &Path, shortcode: &str, generation: &str, source: &dyn FileSource, paths: &[LogicalPath]) {
    let name = Generation::parse(generation).expect("a generation name");
    let generation_dir = root.join(shortcode).join(generation);
    fs::create_dir_all(&generation_dir).expect("create the generation");
    fs::write(generation_dir.join("file-layout.xml"), source.layout().expect("the layout")).expect("write the layout");
    fs::write(
        generation_dir.join("datei.toml"),
        source.configuration().expect("the configuration"),
    )
    .expect("write the configuration");
    let mut files = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        let stored = format!("f{index:04}.bin");
        fs::write(generation_dir.join(&stored), source.file(path).expect("a file of the project"))
            .expect("write a file");
        files.push(format!(
            r#"{{"key":{},"iri":"http://rdfh.ch/{shortcode}/f{index}","stored":"{stored}"}}"#,
            json_string(path.as_str())
        ));
    }
    let manifest = format!(r#"{{"format":"file-manifest","version":1,"files":[{}]}}"#, files.join(","));
    fs::write(generation_dir.join("file-manifest.json"), manifest).expect("write the manifest");
    let token = ReadyToken {
        provenance: Provenance {
            generation: name,
            as_of: "2026-12-01T00:00:00Z".to_string(),
            server: "fixture".to_string(),
            interim_format_version: 1,
            transformation_version: 1,
            inputs_digest: format!("sha256:{}", "0".repeat(64)),
        },
        previous_generation: None,
    };
    let written = root.join(shortcode).join(".ready.tmp");
    fs::write(&written, token.to_bytes()).expect("write the Ready token");
    fs::rename(&written, root.join(shortcode).join(".ready")).expect("rename the Ready token into place");
}

/// `s` as a JSON string.
fn json_string(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
