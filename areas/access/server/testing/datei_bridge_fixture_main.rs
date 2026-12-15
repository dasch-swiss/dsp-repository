//! `datei_bridge_fixture <media data dir> <shortcode> <datei.toml>`: writes the reproduction
//! fixture with that configuration in the VRE bridge's layout, for `just datei-fixture`.

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, shortcode, configuration] = args.as_slice() else {
        eprintln!("usage: datei_bridge_fixture <media data dir> <shortcode> <datei.toml>");
        std::process::exit(2);
    };
    let configuration = std::fs::read(configuration).expect("read the configuration");
    let (project, paths) = datei_bridge_fixture::fixture(configuration);
    let root = PathBuf::from(root);
    datei_bridge_fixture::write_project(
        &root,
        shortcode,
        datei_bridge_fixture::GENERATION,
        &*datei_bridge_fixture::source_of(project),
        &paths,
    );
    println!("{}", root.join(shortcode).display());
}
