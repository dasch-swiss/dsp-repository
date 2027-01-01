use std::fs;
use std::io::Read;
use std::os::unix::fs::symlink;

use shared_stand_in::{Generation, FILE_MANIFEST, SNAPSHOT_FILE};

use crate::test_support::{subtrees, GEN_A, SC};
use crate::Subtree;

struct SevenBytesARead<'a>(&'a [u8]);

impl Read for SevenBytesARead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(7);
        self.0.read(&mut buf[..n])
    }
}

#[test]
fn test_a_generation_holds_only_exactly_its_own_snapshot_and_manifest() {
    let long = "<s> <p> <o> .\n".repeat(20_000);
    let shorter = &long[..long.len() - 1];
    let longer = format!("{long}x");
    let last_differs = format!("{shorter}x");
    let (none, some, other) = (None, Some("{}"), Some("{ }"));
    for (what, snapshot, manifest, same) in [
        ("equal", long.as_str(), some, true),
        ("shorter snapshot", shorter, some, false),
        ("longer snapshot", &longer, some, false),
        ("last byte differs", &last_differs, some, false),
        ("empty snapshot", "", some, false),
        ("other manifest", &long, other, false),
        ("no manifest", &long, none, false),
    ] {
        let (_dir, subtrees) = subtrees();
        for (subtree, name, content) in [
            (Subtree::Sync, SNAPSHOT_FILE, long.as_str()),
            (Subtree::Media, FILE_MANIFEST, "{}"),
        ] {
            let generation = subtrees.root(subtree).join(SC).join(GEN_A);
            fs::create_dir_all(&generation).unwrap();
            fs::write(generation.join(name), content).unwrap();
        }
        let generation = Generation::parse(GEN_A).unwrap();

        let holds = subtrees.holds_output(
            SC,
            &generation,
            &mut SevenBytesARead(snapshot.as_bytes()),
            manifest.map(str::as_bytes),
        );

        assert_eq!(holds, same, "{what}");
    }
}

#[test]
fn test_a_missing_file_a_symlink_or_a_directory_counts_as_different() {
    let (_dir, subtrees) = subtrees();
    let [sync, media] = [Subtree::Sync, Subtree::Media].map(|s| subtrees.root(s).join(SC).join(GEN_A));
    let generation = Generation::parse(GEN_A).unwrap();
    let holds = |manifest: Option<&[u8]>| subtrees.holds_output(SC, &generation, &mut "a".as_bytes(), manifest);
    assert!(!holds(None), "no generation");
    fs::create_dir_all(&sync).unwrap();
    fs::create_dir_all(&media).unwrap();
    let snapshot = sync.join(SNAPSHOT_FILE);
    assert!(!holds(None), "no snapshot");
    fs::write(&snapshot, "a").unwrap();
    assert!(holds(None));
    assert!(!holds(Some(b"{}")), "no manifest");

    for generation in [&sync, &media] {
        let moved = generation.with_file_name("moved");
        fs::rename(generation, &moved).unwrap();
        assert!(!holds(None), "a missing generation: {}", generation.display());
        symlink(&moved, generation).unwrap();
        assert!(!holds(None), "a symlinked generation: {}", generation.display());
        fs::remove_file(generation).unwrap();
        fs::rename(&moved, generation).unwrap();
        assert!(holds(None));
    }

    fs::rename(&snapshot, sync.join("elsewhere")).unwrap();
    symlink(sync.join("elsewhere"), &snapshot).unwrap();
    assert!(!holds(None), "a symlink");
    fs::remove_file(&snapshot).unwrap();
    fs::create_dir(&snapshot).unwrap();
    assert!(!holds(None), "a directory");
}
