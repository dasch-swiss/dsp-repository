//! Match counts: how many alignments each band's guard matches.
//!
//! A count is a **reading of the loaded driving file**, not a property
//! of the band definition — which is what the `content_hash` on every
//! reading is for, and why the surface blanks its counts rather than
//! greying them once that hash stops matching.

use datei_store_build::ir::driven_grid::{self, DrivenBandDef, DrivenGridDef};
use datei_store_build::ir::dt_tables::DtCellDef;
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, ViewId};
use tempfile::TempDir;

/// The Parzival corpus with its generated driving file: two
/// files, four declared witnesses, 62 alignments.
///
/// Deliberately not the Bibles corpus. These tests pin *semantics* —
/// what a guard counts, what "matched by none" means — and every one of
/// them would otherwise reload 34 MB to answer a question a 100 KB
/// fixture answers identically. The scale behaviour has its own
/// `#[ignore]`d test at the foot of this file, following
/// `driven_printer_scale.rs`.
fn loaded_view() -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join("x.sqlite")).unwrap();
    let view = db.ensure_view("driven").unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .unwrap();

    // One file holding every witness's lines, as the Parzival parallel
    // source does: 2 windows x 30 alignments x 4 witnesses.
    let mut lines = String::new();
    for i in 1..=(WINDOWS * PER_WINDOW * WITNESSES) {
        lines.push_str(&format!("<l xml:id=\"l{i}\">line {i}</l>"));
    }
    let tei = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><text><body>{lines}</body></text></TEI>"
    );
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("parzival/syn.xml").unwrap(),
            "parzival/syn.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, &tei, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();

    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", &driving_file()))
        .unwrap();
    (dir, db, view)
}

/// The fixture's shape, named so the assertions below read as arithmetic
/// over it rather than as magic numbers.
const WINDOWS: usize = 2;
const PER_WINDOW: usize = 30;
const WITNESSES: usize = 4;
/// Every alignment the fixture declares.
const ALIGNMENTS: i64 = (WINDOWS * PER_WINDOW) as i64;

/// A driving file over four witnesses, every alignment dense.
///
/// Built here rather than read from `testcorpora/generators/out/`,
/// which is gitignored by design — the generators' README says
/// "generated output, not versioned, regenerate it". A test reading
/// from there passes on a machine that has run the generator and fails
/// on a clean checkout, which is what it did on CI while passing
/// locally.
fn driving_file() -> String {
    const WITS: [&str; WITNESSES] = ["wD", "wm", "wG", "wT"];
    let list: String = WITS.iter().map(|w| format!("<witness xml:id=\"{w}\">{w}</witness>")).collect();
    let domains: String = WITS.iter().map(|w| format!("#{w}")).collect::<Vec<_>>().join(" ");

    let mut groups = String::new();
    let mut l = 1;
    for w in 1..=WINDOWS {
        let mut links = String::new();
        for a in 1..=PER_WINDOW {
            let targets: Vec<String> = (0..WITNESSES)
                .map(|_| {
                    let t = format!("parzival/syn.xml#l{l}");
                    l += 1;
                    t
                })
                .collect();
            links.push_str(&format!("<link xml:id=\"w{w}.{a}\" target=\"{}\"/>", targets.join(" ")));
        }
        groups.push_str(&format!("<linkGrp xml:id=\"w{w}\" domains=\"{domains}\">{links}</linkGrp>"));
    }

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><teiHeader><fileDesc>\
         <sourceDesc><listWit>{list}</listWit></sourceDesc>\
         </fileDesc></teiHeader><standOff>{groups}</standOff></TEI>"
    )
}

fn band(name: &str, guard: &str) -> DrivenBandDef {
    DrivenBandDef {
        name: name.into(),
        guard: guard.into(),
        default_cell: Some(DtCellDef {
            condition: "true".into(),
            value_json: Some(r#"[{"type":"node"}]"#.into()),
            style_json: None,
        }),
        cells: Vec::new(),
    }
}

fn save(db: &mut IrDb, view: ViewId, bands: Vec<DrivenBandDef>) {
    let def = DrivenGridDef { bands };
    db.with_lifecycle_tx(|tx| driven_grid::save_definition(tx.conn(), view, &def))
        .unwrap();
}

/// A guard of `true` paints every alignment; one selecting a routing id
/// paints a countable subset. Both are read from the same evaluation
/// the printer uses, so the number is what will actually paint.
#[test]
fn a_guard_is_counted_against_every_declared_alignment() {
    let (_d, mut db, view) = loaded_view();
    save(&mut db, view, vec![band("all", "true"), band("first", "alignment.index == 0")]);

    let r = db.driven_band_match_counts(view).unwrap().unwrap();
    assert_eq!(r.alignments, ALIGNMENTS);
    assert_eq!(r.counts[0].matched, ALIGNMENTS, "`true` paints every alignment");
    assert_eq!(
        r.counts[1].matched, WINDOWS as i64,
        "`alignment.index == 0` paints the first of each of the 2 windows"
    );
    assert_eq!(r.unmatched, 0, "every alignment is covered by `true`");
    assert_eq!(r.multiply_matched, WINDOWS as i64, "the 2 first-alignments match both bands");
}

/// The figure the surface marks in red. An alignment no guard matches
/// paints *nothing*, and without this reading nothing on the surface
/// says so — the bands all look configured and the gap shows up only as
/// missing text in the output.
#[test]
fn alignments_no_guard_matches_are_counted() {
    let (_d, mut db, view) = loaded_view();
    save(&mut db, view, vec![band("first", "alignment.index == 0")]);

    let r = db.driven_band_match_counts(view).unwrap().unwrap();
    assert_eq!(r.counts[0].matched, WINDOWS as i64);
    assert_eq!(
        r.unmatched,
        ALIGNMENTS - WINDOWS as i64,
        "everything but the first alignment of each window paints nothing"
    );
    assert_eq!(r.unmatched + r.counts[0].matched, r.alignments);
}

/// A `colName(…)` guard needs what each column *holds*, which the
/// cheap path does not load. Pinned because the optimisation that
/// skips that load keys off the guard text: a guard calling it must
/// still get true answers, not the empty string every column would
/// report if the data were missing.
#[test]
fn a_col_name_guard_sees_what_its_column_holds() {
    let (_d, mut db, view) = loaded_view();
    save(
        &mut db,
        view,
        vec![
            band("resolved", r#"colName("wD") != """#),
            band("by-name", r#"colName("wD") == "l""#),
            band("nothing", r#"colName("wD") == "no-such-element""#),
        ],
    );

    let r = db.driven_band_match_counts(view).unwrap().unwrap();
    assert_eq!(
        r.counts[0].matched, ALIGNMENTS,
        "every alignment of this corpus resolves in witness D"
    );
    assert_eq!(
        r.counts[1].matched, ALIGNMENTS,
        "and every one of them is an `l` — read from the node, not guessed"
    );
    assert_eq!(
        r.counts[2].matched, 0,
        "an element name nothing carries matches nothing — proving the \
         column data is real and not a blanket empty string"
    );
}

/// The reading carries the generation it describes, which is what lets
/// the surface tell a current count from one taken before a re-load.
#[test]
fn a_reading_carries_the_hash_it_was_taken_against() {
    let (_d, mut db, view) = loaded_view();
    save(&mut db, view, vec![band("all", "true")]);

    let r = db.driven_band_match_counts(view).unwrap().unwrap();
    let report = db.driving_file_report(view).unwrap().unwrap();
    assert_eq!(
        r.content_hash, report.registry.content_hash,
        "a count is a reading of *this* generation of the file"
    );
    assert!(!r.content_hash.is_empty());
}

/// No driving file is not "counted zero": there is nothing to count
/// against, and the surface says so rather than reporting zeroes that
/// look like a coverage failure.
#[test]
fn an_unloaded_view_has_no_reading_at_all() {
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join("x.sqlite")).unwrap();
    let view = db.ensure_view("v").unwrap();
    save(&mut db, view, vec![band("all", "true")]);

    assert!(
        db.driven_band_match_counts(view).unwrap().is_none(),
        "no driving file means no reading, not a reading of zero"
    );
}

/// A band whose guard does not compile matches nothing rather than
/// everything. The save path rejects such a guard, so this is the
/// belt-and-braces case — a definition written before the validation
/// existed, or through another route.
#[test]
fn an_uncompilable_guard_matches_nothing() {
    let (_d, mut db, view) = loaded_view();
    save(&mut db, view, vec![band("broken", "colName(\"w1553\" ==")]);

    let r = db.driven_band_match_counts(view).unwrap().unwrap();
    assert_eq!(r.counts[0].matched, 0);
    assert_eq!(r.unmatched, r.alignments, "and every alignment is then matched by nothing");
}
