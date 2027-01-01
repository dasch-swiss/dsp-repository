//! The search strings from the realisation declaration: a pair place puts the
//! form diplomatic search finds in the source sequence and the others in the
//! normalized sequence of one string; value and optional places do the same
//! for an attribute and for an element's content. Without a stored
//! declaration the TEI default applies.

use datei_store_build::config::realisation::Realisation;
use datei_store_build::ir::search_profile::SearchProfile;
use datei_store_build::ir::search_strings::{for_each_search_string, AncestorSets, WindowSets};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

fn project(body: &str, declared: Option<&str>) -> (TempDir, IrDb, ViewId) {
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
        tx.conn().execute(
            "UPDATE view_config SET value = 'none' WHERE view_id = ?1 AND key = 'view.chunking'",
            [view.0],
        )?;
        Ok(())
    })
    .expect("whole");
    db.rebuild_route_map(view).expect("route map");
    if let Some(declared) = declared {
        declare(&mut db, declared);
    }
    (dir, db, view)
}

fn declare(db: &mut IrDb, json: &str) {
    let list: Vec<Realisation> = serde_json::from_str(json).expect("realisations");
    db.with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &list))
        .expect("declare");
}

/// One search string: its source and normalized tokens as text.
#[derive(Debug, PartialEq, Eq)]
struct Pair {
    source: String,
    normalized: String,
}

fn strings(db: &mut IrDb, view: ViewId) -> Vec<Pair> {
    db.with_lifecycle_tx(|tx| {
        let mut out = Vec::new();
        for_each_search_string(
            tx.conn(),
            view,
            &SearchProfile::default_profile(),
            &mut AncestorSets::default(),
            &mut WindowSets::default(),
            |s| {
                out.push(Pair {
                    source: s.tokens.iter().map(|t| t.diplomatic.as_str()).collect::<Vec<_>>().join(" "),
                    normalized: s
                        .norm_tokens
                        .iter()
                        .map(|t| t.normalized.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                });
                Ok::<(), IrError>(())
            },
        )?;
        Ok(out)
    })
    .expect("walk")
}

fn walk(body: &str, declared: Option<&str>) -> Vec<Pair> {
    let (_dir, mut db, view) = project(body, declared);
    strings(&mut db, view)
}

fn pair(source: &str, normalized: &str) -> Pair {
    Pair { source: source.into(), normalized: normalized.into() }
}

const SPELLING: &str = r#"[{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}]"#;

#[test]
fn test_choice_sic_corr_without_declaration_is_one_string_in_two_sequences() {
    let got = walk("<p>a <choice><sic>Zeyt</sic><corr>Zeit</corr></choice> b</p>", None);
    assert_eq!(got, [pair("a zeyt b", "a zeit b")]);
}

#[test]
fn test_choice_abbr_expan_and_orig_reg_without_declaration_are_one_string() {
    let got = walk(
        "<p><choice><abbr>dn</abbr><expan>dominus</expan></choice> <choice><orig>vnd</orig><reg>und</reg></choice></p>",
        None,
    );
    assert_eq!(got, [pair("dn vnd", "dominus und")]);
}

#[test]
fn test_subst_del_add_without_declaration_is_two_readings() {
    let got = walk("<p>a <subst><del>x</del><add>y</add></subst> b</p>", None);
    assert_eq!(got, [pair("a x b", "a x b"), pair("a y b", "a y b")]);
}

#[test]
fn test_app_lem_rdg_without_declaration_is_two_readings() {
    let got = walk("<p>a <app><lem>x</lem><rdg wit=\"#B\">y</rdg></app> b</p>", None);
    assert_eq!(got, [pair("a x b", "a x b"), pair("a y b", "a y b")]);
}

#[test]
fn test_optional_deleted_without_declaration_is_read_with_and_without() {
    let got = walk("<p>a <del>x</del> b</p>", None);
    assert_eq!(got, [pair("a x b", "a x b"), pair("a b", "a b")]);
}

#[test]
fn test_optional_supplied_is_one_string_with_its_content_in_the_normalized_sequence_only() {
    let got = walk("<p>a <supplied>x</supplied> b</p>", None);
    assert_eq!(got, [pair("a b", "a x b")]);
}

#[test]
fn test_several_supplied_in_a_segment_are_one_string() {
    let got = walk(
        "<p>a <supplied>x</supplied> b <supplied>y</supplied> c<supplied>z</supplied></p>",
        None,
    );
    assert_eq!(got, [pair("a b c", "a x b y cz")]);
}

#[test]
fn test_supplied_beside_a_deletion_leaves_the_deletions_two_readings() {
    let got = walk("<p>a <supplied>x</supplied> <del>y</del> b</p>", None);
    assert_eq!(got, [pair("a y b", "a x y b"), pair("a b", "a x b")]);
}

#[test]
fn test_supplied_inside_a_form_of_the_source_sequence_is_not_read() {
    let got = walk(
        "<p>a <choice><sic>b<supplied>x</supplied></sic><corr>c</corr></choice> d</p>",
        None,
    );
    assert_eq!(got, [pair("a b d", "a c d")]);
}

#[test]
fn test_value_place_gives_the_value_to_the_normalized_sequence() {
    let got = walk("<p><w norm=\"Zeit\">Zeyt</w></p>", Some(SPELLING));
    assert_eq!(got, [pair("zeyt", "zeit")]);
}

#[test]
fn test_value_place_with_the_value_level_found_puts_the_value_in_the_source_sequence_too() {
    let declared = r#"[{"name":"spelling","places":[{"element":"w","attribute":"norm"}],
        "search":{"diplomatic":["text","norm"]}}]"#;
    let got = walk("<p><w norm=\"Zeit\">Zeyt</w></p>", Some(declared));
    assert_eq!(got.len(), 1);
    assert!(got[0].source.contains("zeyt") && got[0].source.contains("zeit"), "{got:?}");
    assert_eq!(got[0].normalized, "zeit");
}

#[test]
fn test_orig_value_place_puts_the_attribute_in_source_and_the_content_in_normalized() {
    let declared = r#"[{"name":"original","places":[{"element":"w","attribute":"orig"}]}]"#;
    let got = walk("<p><w orig=\"Zeyt\">Zeit</w></p>", Some(declared));
    assert_eq!(got, [pair("zeyt", "zeit")]);
}

#[test]
fn test_declared_pair_with_both_forms_found_is_two_readings() {
    let declared = r#"[{"name":"corrections","places":[{"element":"choice","forms":["sic","corr"]}],
        "search":{"diplomatic":["sic","corr"]}}]"#;
    let got = walk("<p><choice><sic>x</sic><corr>y</corr></choice></p>", Some(declared));
    assert_eq!(got, [pair("x", "x"), pair("y", "y")]);
}

#[test]
fn test_fingerprint_changes_with_the_declaration() {
    let (_dir, mut db, _view) = project("<p>a</p>", None);
    let fingerprint = |db: &mut IrDb| {
        db.with_lifecycle_tx(|tx| search_index::fingerprint(tx.conn()))
            .expect("fingerprint")
    };
    let default = fingerprint(&mut db);
    declare(&mut db, SPELLING);
    let spelling = fingerprint(&mut db);
    assert_ne!(
        default.parts[&search_index::Part::Realisations],
        spelling.parts[&search_index::Part::Realisations]
    );
    assert_ne!(default.overall, spelling.overall);
    declare(&mut db, r#"[{"name":"spelling","places":[{"element":"w","attribute":"reg"}]}]"#);
    let changed = fingerprint(&mut db);
    assert_ne!(
        spelling.parts[&search_index::Part::Realisations],
        changed.parts[&search_index::Part::Realisations]
    );
}

// A gap inside a form is a break in the sequence that reads the form only.

#[test]
fn test_pair_gap_inside_the_source_form_does_not_split_the_normalized_word() {
    let got = walk("<p>x<choice><orig><hi>a</hi> <hi>b</hi></orig><reg>s</reg></choice>y</p>", None);
    assert_eq!(got, [pair("xa by", "xsy")]);
}

#[test]
fn test_pair_gap_inside_the_normalized_form_does_not_split_the_source_word() {
    let got = walk("<p>x<choice><orig>a</orig><reg><hi>s</hi> <hi>t</hi></reg></choice>y</p>", None);
    assert_eq!(got, [pair("xay", "xs ty")]);
}

#[test]
fn test_pretty_printed_pair_orig_first_gives_each_sequence_its_own_gaps() {
    let got = walk(
        "<p>x<choice>\n <orig>\n  <hi>a</hi>\n  <hi>b</hi>\n </orig>\n <reg>\n  <hi>s</hi>\n  <hi>t</hi>\n </reg>\n</choice>y</p>",
        None,
    );
    assert_eq!(got, [pair("xa by", "xs ty")]);
}

#[test]
fn test_pretty_printed_pair_reg_first_gives_each_sequence_its_own_gaps() {
    let got = walk(
        "<p>x<choice>\n <reg>\n  <hi>s</hi>\n  <hi>t</hi>\n </reg>\n <orig>\n  <hi>a</hi>\n  <hi>b</hi>\n </orig>\n</choice>y</p>",
        None,
    );
    assert_eq!(got, [pair("xa by", "xs ty")]);
}

#[test]
fn test_pair_nested_in_supplied_is_read_by_the_normalized_sequence() {
    let got = walk(
        "<p>a <supplied>b <choice><orig>c</orig><reg><hi>s</hi> <hi>t</hi></reg></choice>u</supplied> d</p>",
        None,
    );
    assert_eq!(got, [pair("a d", "a b s tu d")]);
}
