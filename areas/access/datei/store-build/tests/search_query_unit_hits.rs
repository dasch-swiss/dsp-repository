//! `search_query::unit_hits` against built indexes: the display positions
//! of the units a query hits with every word, in a chunked, a `Whole` and a
//! `file_driven` view, and a passed deadline.

use std::collections::BTreeSet;
use std::time::Instant;

use datei_store_build::ir::search_query::{search, unit_hits, Case, Form, SearchOutcome, Switches, Vocabulary, BUDGET};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{driving_file, fields_index, search_index, IrDb, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};

const LABEL: &str = "V";

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

fn sql(db: &mut IrDb, batch: &str) {
    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(batch)?)).expect(batch);
}

/// A view with `files` registered, loaded and bound in order, as `(path, body)`.
fn open_view(files: &[(&str, &str)]) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view(LABEL).expect("view");
    for (i, (path, body)) in files.iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &tei(body), &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    (dir, db, view)
}

/// The route map, Layer B and the search index of `view`.
fn index(db: &mut IrDb, view: ViewId) {
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    search_index::build(db, |_| {}).expect("build");
}

fn one_chunk_per_file(bodies: &[&str]) -> Vec<(String, String)> {
    bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (format!("f{i}.xml"), b.to_string()))
        .collect()
}

/// One view over `files`, one chunk per file, or one unit when `whole`.
fn chunked(files: &[&str], whole: bool) -> (TempDir, IrDb, ViewId) {
    let named = one_chunk_per_file(files);
    let refs: Vec<(&str, &str)> = named.iter().map(|(p, b)| (p.as_str(), b.as_str())).collect();
    let (dir, mut db, view) = open_view(&refs);
    if whole {
        sql(
            &mut db,
            &format!(
                "UPDATE view_config SET value = 'none' \
                 WHERE view_id = {} AND key = 'view.chunking'",
                view.0
            ),
        );
    }
    index(&mut db, view);
    (dir, db, view)
}

/// A split at `pb` of one file.
fn split(body: &str) -> (TempDir, IrDb, ViewId) {
    let (dir, mut db, view) = open_view(&[("f0.xml", body)]);
    for (key, value) in [("mode", "per_element"), ("split_element", "pb")] {
        sql(
            &mut db,
            &format!(
                "INSERT INTO view_config (view_id, key, value) \
                 SELECT {v}, 'split_config.' || id || '.{key}', '{value}' \
                 FROM source_files",
                v = view.0
            ),
        );
    }
    index(&mut db, view);
    (dir, db, view)
}

/// `unit_hits` of `input` in `view` under `deadline`.
fn hits_by(db: &mut IrDb, view: ViewId, input: &str, deadline: Instant) -> Option<BTreeSet<usize>> {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let words =
            match search(conn, &vocab, &profile, input, NORM, None, None, Instant::now() + BUDGET).expect("search") {
                SearchOutcome::Matched { words, .. } => words,
                other => panic!("{input}: {other:?}"),
            };
        Ok(unit_hits(conn, view, LABEL, &words, deadline).expect("unit_hits"))
    })
    .expect("tx")
}

fn hits(db: &mut IrDb, view: ViewId, input: &str) -> BTreeSet<usize> {
    hits_by(db, view, input, Instant::now() + BUDGET).expect("within the budget")
}

fn set(positions: &[usize]) -> BTreeSet<usize> {
    positions.iter().copied().collect()
}

#[test]
fn a_chunked_view_gives_the_positions_of_the_chunks_hit() {
    let (_dir, mut db, view) = chunked(&["<p>rot</p>", "<p>blau</p>", "<p>rot blau</p>"], false);
    assert_eq!(hits(&mut db, view, "rot"), set(&[0, 2]));
    assert_eq!(hits(&mut db, view, "blau"), set(&[1, 2]));
}

#[test]
fn a_whole_view_is_position_zero() {
    let (_dir, mut db, view) = chunked(&["<p>rot</p>", "<p>blau</p>"], true);
    assert_eq!(hits(&mut db, view, "rot"), set(&[0]));
    assert_eq!(hits(&mut db, view, "rot blau"), set(&[0]));
}

#[test]
fn a_token_across_a_chunk_boundary_counts_in_both_units() {
    let body = "<p>alpha<pb n=\"1\"/>beta</p><p>ga<pb n=\"2\" break=\"no\"/>mma delta</p>";
    let (_dir, mut db, view) = split(body);
    assert_eq!(hits(&mut db, view, "gamma"), set(&[0, 1]));
    assert_eq!(hits(&mut db, view, "gamma delta"), set(&[1]));
}

#[test]
fn a_two_word_query_keeps_the_units_with_both_words() {
    let (_dir, mut db, view) = chunked(&["<p>rot</p>", "<p>rot blau</p>", "<p>blau</p>", "<p>blau rot</p>"], false);
    assert_eq!(hits(&mut db, view, "rot blau"), set(&[1, 3]));
}

#[test]
fn a_phrase_keeps_the_units_holding_it() {
    let (_dir, mut db, view) = chunked(&["<p>rot blau</p>", "<p>blau rot</p>", "<p>rot gelb blau</p>"], false);
    assert_eq!(hits(&mut db, view, "\"rot blau\""), set(&[0]));
}

#[test]
fn a_file_driven_view_gives_the_windows_a_row_lies_in() {
    let link = r##"<link xml:id="L" target="a.xml#v1 b.xml#v1"/>"##;
    let driving = format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/><witness xml:id="wB"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>
<linkGrp type="alignment" xml:id="w1" n="One" domains="#wA #wB">{link}</linkGrp>
<linkGrp type="alignment" xml:id="w2" n="Two" domains="#wA #wB"><ptr xml:id="P" target="a.xml#v2"/></linkGrp>
</standOff></TEI>"##
    );
    let files = [
        ("a.xml", r#"<ab xml:id="v1">luz</ab><ab xml:id="v2">luz y agua</ab>"#),
        ("b.xml", r#"<ab xml:id="v1">sol</ab>"#),
    ];
    let (_dir, mut db, view) = open_view(&files);
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("kind");
    db.with_lifecycle_tx(|tx| driving_file::load(tx.conn(), view, "d.xml", &driving))
        .expect("load driving file");
    search_index::build(&mut db, |_| {}).expect("build");
    assert_eq!(hits(&mut db, view, "luz"), set(&[0, 1]));
    assert_eq!(hits(&mut db, view, "sol"), set(&[0]));
    assert_eq!(hits(&mut db, view, "luz sol"), set(&[0]));
}

#[test]
fn a_passed_deadline_gives_none_and_the_connection_still_works() {
    let (_dir, mut db, view) = chunked(&["<p>rot</p>"], false);
    assert_eq!(hits_by(&mut db, view, "rot", Instant::now()), None);
    assert_eq!(hits(&mut db, view, "rot"), set(&[0]));
}

#[test]
fn the_positions_are_the_ones_the_finder_lists_when_chunk_order_differs_from_chunk_index() {
    let (_dir, mut db, view) = chunked(&["<p>wa</p>", "<p>wb</p>", "<p>wc</p>"], false);
    // Reverse the display order and label each chunk by its file's index.
    sql(
        &mut db,
        &format!(
            "UPDATE chunk_orders SET order_index = 100 - order_index WHERE view_id = {v}; \
             INSERT OR REPLACE INTO chunk_labels (view_id, root_node_id, label) \
             SELECT view_id, root_node_id, 'L' || chunk_idx FROM route_map WHERE view_id = {v};",
            v = view.0
        ),
    );
    let rows = db
        .with_lifecycle_tx(|tx| fields_index::read_view(tx.conn(), view))
        .expect("read_view");
    for (i, word) in ["wa", "wb", "wc"].into_iter().enumerate() {
        let listed = rows.units.iter().find(|u| u.label == format!("L{i}")).expect("unit").n;
        assert_eq!(listed, 2 - i, "the listing reverses the chunks");
        assert_eq!(hits(&mut db, view, word), set(&[listed]), "{word}");
    }
}
