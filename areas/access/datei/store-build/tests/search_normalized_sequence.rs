//! The normalized token sequence: a value place `w/@norm` makes an element
//! give an attribute's value to the normalized form in place of its
//! content. Each fixture is walked (the two sequences of a search string) and
//! built (the columns and tables of the index). A project without the place
//! indexes as before.

use std::collections::BTreeSet;

use datei_store_build::config::realisation::Realisation;
use datei_store_build::ir::search_profile::SearchProfile;
use datei_store_build::ir::search_strings::{for_each_search_string, AncestorSets, Span, Token, WindowSets};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use rusqlite::Connection;
use tempfile::TempDir;

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

type Configure = fn(&Connection, ViewId, i64);

fn project(body: &str, configure: Configure) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("view-1").expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, &tei(body), &ConflictMap::default()).expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        configure(tx.conn(), view, sf.0);
        Ok(())
    })
    .expect("configure");
    db.rebuild_route_map(view).expect("route map");
    (dir, db, view)
}

fn whole(conn: &Connection, view: ViewId, _sf: i64) {
    conn.execute(
        "UPDATE view_config SET value = 'none' WHERE view_id = ?1 AND key = 'view.chunking'",
        [view.0],
    )
    .expect("chunking none");
}

fn split_at_pb(conn: &Connection, view: ViewId, sf: i64) {
    for (key, value) in [("mode", "per_element"), ("split_element", "pb")] {
        conn.execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
            rusqlite::params![view.0, format!("split_config.{sf}.{key}"), value],
        )
        .expect("split config");
    }
}

/// The default profile and, for `Some(attribute)`, the TEI default
/// declaration with a value place `w/@attribute` added.
struct Setup {
    profile: SearchProfile,
    realisations: Vec<Realisation>,
}

fn profile(attribute: Option<&str>) -> Setup {
    let profile = SearchProfile::default_profile();
    profile.validate().expect("valid profile");
    let mut realisations = Vec::new();
    if let Some(a) = attribute {
        realisations = datei_store_build::processing::realisation::tei_default_declaration().to_vec();
        realisations.push(
            serde_json::from_str(&format!(
                r#"{{"name":"spelling","places":[{{"element":"w","attribute":"{a}"}}]}}"#
            ))
            .expect("realisation"),
        );
    }
    Setup { profile, realisations }
}

fn declare(db: &mut IrDb, setup: &Setup) {
    if !setup.realisations.is_empty() {
        db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &setup.realisations))
            .expect("realisations");
    }
}

/// One search string's two sequences.
struct Emitted {
    segment_seq: u32,
    unit: i64,
    tokens: Vec<Token>,
    norm_tokens: Vec<Token>,
}

impl Emitted {
    fn source(&self) -> String {
        join(&self.tokens, |t| &t.diplomatic)
    }

    fn normalized(&self) -> String {
        join(&self.norm_tokens, |t| &t.normalized)
    }
}

fn join(tokens: &[Token], form: impl Fn(&Token) -> &str) -> String {
    tokens.iter().map(form).collect::<Vec<_>>().join(" ")
}

fn walk(db: &mut IrDb, view: ViewId, setup: &Setup) -> Vec<Emitted> {
    declare(db, setup);
    let profile = &setup.profile;
    db.with_lifecycle_tx(|tx| {
        let mut out = Vec::new();
        for_each_search_string(
            tx.conn(),
            view,
            profile,
            &mut AncestorSets::default(),
            &mut WindowSets::default(),
            |s| {
                out.push(Emitted {
                    segment_seq: s.segment_seq,
                    unit: s.unit,
                    tokens: s.tokens.to_vec(),
                    norm_tokens: s.norm_tokens.to_vec(),
                });
                Ok::<(), IrError>(())
            },
        )?;
        Ok(out)
    })
    .expect("walk")
}

fn run(body: &str, setup: &Setup, configure: Configure) -> (TempDir, IrDb, ViewId, Vec<Emitted>) {
    let (dir, mut db, view) = project(body, configure);
    let out = walk(&mut db, view, setup);
    (dir, db, view, out)
}

fn set_profile(db: &mut IrDb, setup: &Setup) {
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), &setup.profile))
        .expect("profile");
    declare(db, setup);
}

fn strings(db: &mut IrDb, q: &str) -> Vec<String> {
    db.with_lifecycle_tx(|tx| {
        Ok(tx
            .conn()
            .prepare(q)?
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?)
    })
    .expect(q)
}

fn blobs(db: &mut IrDb, column: &str) -> Vec<Option<Vec<u8>>> {
    let q = format!("SELECT {column} FROM search_segments ORDER BY id");
    db.with_lifecycle_tx(|tx| {
        Ok(tx
            .conn()
            .prepare(&q)?
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<Option<Vec<u8>>>, _>>()?)
    })
    .expect(&q)
}

/// The spans blob encoding of `search_segments.spans`.
fn blob(tokens: &[Token]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((tokens.len() as u32).to_le_bytes());
    for t in tokens {
        out.extend((t.spans.len() as u32).to_le_bytes());
        for sp in &t.spans {
            out.extend(sp.text_node_id.0.to_le_bytes());
            out.extend(sp.doc_order.to_le_bytes());
            out.extend(sp.char_start.to_le_bytes());
            out.extend(sp.char_end.to_le_bytes());
            out.extend(sp.ancestor_set_id.to_le_bytes());
        }
    }
    out
}

const KELLER_PAIR: &str = "<p><w norm=\"Naturwissenschaften\">Naturwissen-</w><lb/><anchor/>\
                           <w norm=\"\">schaften</w><w>,</w></p>";
const KELLER_PAIR_ACROSS_PB: &str = "<p><w norm=\"Naturwissenschaften\">Naturwissen-</w><pb/><lb/>\
                                     <anchor/><w norm=\"\">schaften</w><w>,</w></p>";

#[test]
fn a_split_word_gives_its_normalized_form_from_the_first_half() {
    let (_d, _db, _v, out) = run(KELLER_PAIR, &profile(Some("norm")), whole);
    assert_eq!(out.len(), 1);
    let s = &out[0];
    assert_eq!(s.source(), "naturwissen schaften");
    assert_eq!(s.normalized(), "naturwissenschaften");
    assert_eq!(
        s.norm_tokens.iter().map(|t| t.case_form.as_str()).collect::<Vec<_>>(),
        ["Naturwissenschaften"]
    );
    // The normalized token stands for the first half's text node, whole.
    let first = &s.tokens[0].spans[0];
    let chars = "Naturwissen-".chars().count() as u32;
    assert_eq!(s.norm_tokens[0].spans, [Span { char_start: 0, char_end: chars, ..*first }]);
    // The source sequence keeps both halves' spans as written.
    assert_eq!(s.tokens[0].spans[0].char_end, chars - 1);
}

#[test]
fn the_source_sequence_is_what_the_same_project_without_the_place_gives() {
    let (_d, _db, _v, with) = run(KELLER_PAIR, &profile(Some("norm")), whole);
    let (_d2, _db2, _v2, without) = run(KELLER_PAIR, &profile(None), whole);
    assert_eq!(with[0].tokens, without[0].tokens);
    assert_eq!(without[0].norm_tokens, without[0].tokens);
}

#[test]
fn a_page_break_between_the_halves_leaves_the_token_with_the_first_half() {
    let (_d, _db, _v, out) = run(KELLER_PAIR_ACROSS_PB, &profile(Some("norm")), whole);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].source(), "naturwissen schaften");
    assert_eq!(out[0].normalized(), "naturwissenschaften");

    // Units split at the page break: the first half and its normalized token
    // lie in the first unit; the second half's segment has no normalized token.
    let body = format!("<pb/>{KELLER_PAIR_ACROSS_PB}");
    let (_d, _db, _v, out) = run(&body, &profile(Some("norm")), split_at_pb);
    let rows: Vec<(u32, i64, String, String)> = out
        .iter()
        .map(|s| (s.segment_seq, s.unit, s.source(), s.normalized()))
        .collect();
    assert_eq!(
        rows,
        [
            (0, out[0].unit, "naturwissen".to_string(), "naturwissenschaften".to_string()),
            (1, out[1].unit, "schaften".to_string(), String::new()),
        ]
    );
    assert_ne!(out[0].unit, out[1].unit);
}

#[test]
fn a_word_gives_its_attribute_and_keeps_the_case_of_the_value() {
    let (_d, _db, _v, out) = run(
        "<p><w norm=\"und\">vnd</w> <w norm=\"Und\">vnd</w> <w>sind</w></p>",
        &profile(Some("norm")),
        whole,
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].source(), "vnd vnd sind");
    assert_eq!(out[0].normalized(), "und und sind");
    assert_eq!(
        out[0].norm_tokens.iter().map(|t| t.case_form.as_str()).collect::<Vec<_>>(),
        ["und", "Und", "sind"]
    );
}

#[test]
fn a_word_inside_del_and_add_keeps_the_readings() {
    let body = "<p><w>a</w><del><w norm=\"und\">vnd</w></del><add><w norm=\"Und\">vnd</w></add></p>";
    let (_d, _db, _v, with) = run(body, &profile(Some("norm")), whole);
    let (_d2, _db2, _v2, without) = run(body, &profile(None), whole);
    assert_eq!(with.len(), without.len());
    assert_eq!(without.len(), 4);
    let source: Vec<String> = with.iter().map(Emitted::source).collect();
    assert_eq!(source, without.iter().map(Emitted::source).collect::<Vec<_>>());
    // Each reading's normalized sequence is its source sequence with `vnd`
    // given as the attribute says.
    let normalized: Vec<String> = with.iter().map(Emitted::normalized).collect();
    let expected: Vec<String> = source
        .iter()
        .map(|s| s.replace("vnd vnd", "und und").replace("vnd", "und"))
        .collect();
    assert_eq!(normalized, expected);
    assert_eq!(source, ["a vnd vnd", "a", "a vnd", "a vnd"].map(String::from));
    // The `add` word's value keeps its case in the case-kept form.
    let case_forms: Vec<String> = with.iter().map(|s| join(&s.norm_tokens, |t| &t.case_form)).collect();
    assert_eq!(case_forms, ["a und Und", "a", "a und", "a Und"].map(String::from));
    assert_eq!(with.iter().map(|s| s.segment_seq).collect::<Vec<_>>(), vec![0; 4]);
}

#[test]
fn an_element_with_the_attribute_but_no_text_gives_nothing() {
    let (_d, _db, _v, out) = run("<p><w>a</w><w norm=\"x\"><lb/></w><w>b</w></p>", &profile(Some("norm")), whole);
    assert_eq!(out[0].source(), "a b");
    assert_eq!(out[0].normalized(), "a b");
}

#[test]
fn a_page_break_inside_the_element_leaves_the_value_with_the_text_before_it() {
    let (_d, _db, _v, out) = run(
        "<pb/><p><w norm=\"X\">foo, <pb/>bar</w></p>",
        &profile(Some("norm")),
        split_at_pb,
    );
    let rows: Vec<(u32, String, String)> = out.iter().map(|s| (s.segment_seq, s.source(), s.normalized())).collect();
    assert_eq!(
        rows,
        [
            (0, "foo".to_string(), "x".to_string()),
            (1, "bar".to_string(), String::new()),
        ]
    );
    assert_ne!(out[0].unit, out[1].unit);
    let foo = &out[0].tokens[0].spans[0];
    assert_eq!(
        out[0].norm_tokens[0].spans,
        [Span {
            char_start: 0,
            char_end: "foo, ".chars().count() as u32,
            ..*foo
        }]
    );
}

#[test]
fn an_inner_element_inside_the_content_gives_no_value_of_its_own() {
    let body = "<p><w norm=\"AB\"><w norm=\"A\">a</w>b</w></p>";
    let (_d, _db, _v, out) = run(body, &profile(Some("norm")), whole);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].source(), "a b");
    assert_eq!(out[0].normalized(), "ab");
}

fn fingerprint_with(profile: &Setup) -> String {
    let (_d, mut db, _view) = project("<p><w norm=\"und\">vnd</w></p>", whole);
    set_profile(&mut db, profile);
    db.with_lifecycle_tx(|tx| search_index::fingerprint(tx.conn()))
        .expect("fingerprint")
        .overall
}

#[test]
fn the_fingerprint_differs_with_and_without_the_place() {
    assert_ne!(fingerprint_with(&profile(Some("norm"))), fingerprint_with(&profile(None)));
}

fn built(body: &str, p: &Setup, configure: Configure) -> (TempDir, IrDb) {
    let (dir, mut db, _view) = project(body, configure);
    set_profile(&mut db, p);
    search_index::build(&mut db, |_| {}).expect("build");
    (dir, db)
}

#[test]
fn the_index_holds_both_sequences_and_their_vocabularies() {
    let (_d, mut db) = built(KELLER_PAIR, &profile(Some("norm")), whole);
    assert_eq!(
        strings(&mut db, "SELECT case_forms FROM search_segments"),
        ["Naturwissen schaften"]
    );
    assert_eq!(strings(&mut db, "SELECT dipl FROM search_segments"), ["naturwissen schaften"]);
    assert_eq!(strings(&mut db, "SELECT norm FROM search_segments"), ["naturwissenschaften"]);
    assert_eq!(
        strings(&mut db, "SELECT norm_case FROM search_segments"),
        ["Naturwissenschaften"]
    );

    let (_d2, _db2, _v2, out) = run(KELLER_PAIR, &profile(Some("norm")), whole);
    assert_eq!(blobs(&mut db, "spans"), [Some(blob(&out[0].tokens))], "the source spans");
    let norm_spans = blobs(&mut db, "norm_spans").remove(0).expect("norm_spans");
    assert_eq!(norm_spans.len(), 4 + 4 + 28);
    // The normalized token's span is the first half's text node, whole.
    let text_chars = u32::from_le_bytes(norm_spans[8 + 8 + 8 + 4..8 + 8 + 8 + 8].try_into().unwrap());
    assert_eq!(text_chars, "Naturwissen-".chars().count() as u32);

    let vocab = strings(
        &mut db,
        "SELECT case_form || '/' || dipl || '/' || norm || '/' || freq FROM search_vocab \
         ORDER BY case_form",
    );
    assert_eq!(vocab, ["Naturwissen/naturwissen/naturwissen/1", "schaften/schaften/schaften/1"]);
    let norm_vocab = strings(&mut db, "SELECT norm_case || '/' || norm || '/' || freq FROM search_norm_vocab");
    assert_eq!(
        norm_vocab,
        [
            "Naturwissen/naturwissen/1",
            "Naturwissenschaften/naturwissenschaften/1",
            "schaften/schaften/1"
        ],
        "the normalized sequence's tokens and the source sequence's normalized forms"
    );
    assert_eq!(
        strings(&mut db, "SELECT src_norm || '|' || src_norm_case FROM search_segments"),
        ["naturwissen schaften|Naturwissen schaften"]
    );

    // The FST holds the terms of both sequences.
    let bytes: Vec<u8> = db
        .with_lifecycle_tx(|tx| Ok(tx.conn().query_row("SELECT bytes FROM search_fst", [], |r| r.get(0))?))
        .expect("fst");
    let set = fst::Set::new(bytes).expect("fst set");
    let terms: BTreeSet<String> = {
        use fst::{IntoStreamer, Streamer};
        let mut s = set.stream().into_stream();
        let mut out = BTreeSet::new();
        while let Some(k) = s.next() {
            out.insert(String::from_utf8(k.to_vec()).expect("utf8"));
        }
        out
    };
    assert_eq!(
        terms,
        BTreeSet::from(["naturwissen", "naturwissenschaften", "schaften"].map(String::from))
    );

    // The case-sensitive normalized index finds the row by its case-kept form.
    let tag = |c: char| char::from_u32(0xE0000 + u32::from(c)).expect("tag");
    let term = format!("{}aturwissenschaften", tag('N'));
    assert_eq!(
        strings(
            &mut db,
            &format!(
                "SELECT CAST(rowid AS TEXT) FROM search_norm_case_fts \
                 WHERE search_norm_case_fts MATCH '\"{term}\"'"
            )
        ),
        ["1"]
    );
}

#[test]
fn a_project_without_the_place_indexes_as_before() {
    let body = "<p><w norm=\"und\">vnd</w> <w>Sind</w></p>";
    let (_d, mut db) = built(body, &profile(None), whole);
    assert_eq!(strings(&mut db, "SELECT case_forms FROM search_segments"), ["vnd Sind"]);
    assert_eq!(strings(&mut db, "SELECT dipl FROM search_segments"), ["vnd sind"]);
    assert_eq!(strings(&mut db, "SELECT norm FROM search_segments"), ["vnd sind"]);
    assert_eq!(strings(&mut db, "SELECT norm_case FROM search_segments"), ["vnd Sind"]);
    assert_eq!(
        strings(&mut db, "SELECT src_norm || src_norm_case FROM search_segments"),
        [""],
        "the sequences are one: the normalized columns hold them"
    );
    let (_d2, _db2, _v2, out) = run(body, &profile(None), whole);
    assert_eq!(blobs(&mut db, "spans"), [Some(blob(&out[0].tokens))]);
    assert_eq!(blobs(&mut db, "norm_spans"), [None]);
    assert_eq!(
        strings(
            &mut db,
            "SELECT case_form || '/' || dipl || '/' || norm || '/' || freq FROM search_vocab \
             ORDER BY case_form"
        ),
        ["Sind/sind/sind/1", "vnd/vnd/vnd/1"]
    );
    assert_eq!(
        strings(
            &mut db,
            "SELECT norm_case || '/' || norm || '/' || freq FROM search_norm_vocab \
             ORDER BY norm_case"
        ),
        ["Sind/sind/1", "vnd/vnd/1"]
    );
}
