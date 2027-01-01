//! Every reader of node text agrees on word boundaries: the label, sort key,
//! table value, search tokens and snippet of an element give the words the
//! element's whitespace holds; the page gives the same words except where
//! element-only content runs its children together.

#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use datei_store_build::config::{ChunkSortPreset, Direction, LabelGenerator, LabelPart, Occurrence, SortKey, Target};
use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
use datei_store_build::ir::route::{list_route_map_for_conn, rebuild_route_map_in_conn};
use datei_store_build::ir::search_profile::SearchProfile;
use datei_store_build::ir::search_query::{
    results, search, Case, Form, Listing, SearchOutcome, Switches, Vocabulary, BUDGET,
};
use datei_store_build::ir::search_strings::{for_each_search_string, AncestorSets, WindowSets};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{
    chunk_labels, chunk_orders, fields_index, search_index, view_spec, IrDb, IrError, Position, SpacingOverride,
    ViewId, WhitespaceConfig,
};
use datei_store_build::odd::conflict::ConflictMap;
use rusqlite::Connection;
use support::Shown;
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

struct Fixture {
    name: &'static str,
    /// The element every reader reads; the fixture's markup is that element.
    target: &'static str,
    markup: &'static str,
    overrides: fn() -> Vec<SpacingOverride>,
    /// The words of every reader but the page.
    words: &'static [&'static str],
    /// The words of the page.
    page_words: &'static [&'static str],
}

fn no_overrides() -> Vec<SpacingOverride> {
    Vec::new()
}

fn no_space_before_punctuation() -> Vec<SpacingOverride> {
    vec![SpacingOverride {
        selector: "tei-w".into(),
        at: Some(Position::Before),
        space: Some(false),
        pattern: Some("^[.,;:!?]{1,3}$".into()),
        move_edges_out: false,
    }]
}

fn quote_edges_out() -> Vec<SpacingOverride> {
    vec![SpacingOverride {
        selector: "tei-quote".into(),
        at: None,
        space: None,
        pattern: None,
        move_edges_out: true,
    }]
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "words in a paragraph on separate lines",
        target: "p",
        markup: "<p>\n  <w>a</w>\n  <w>b</w>\n</p>",
        overrides: no_overrides,
        words: &["a", "b"],
        page_words: &["a", "b"],
    },
    Fixture {
        name: "entries of a bibliography",
        target: "listBibl",
        markup: "<listBibl>\n<bibl>Meier</bibl>\n<bibl>Briefe</bibl>\n</listBibl>",
        overrides: no_overrides,
        words: &["Meier", "Briefe"],
        page_words: &["MeierBriefe"],
    },
    Fixture {
        name: "a preserved space before an end tag, then punctuation",
        target: "head",
        markup: "<head><hi xml:space=\"preserve\"><w>Meier</w> </hi>(Briefe</head>",
        overrides: no_overrides,
        words: &["Meier", "(Briefe"],
        page_words: &["Meier", "(Briefe"],
    },
    Fixture {
        name: "punctuation between entries of a bibliography",
        target: "listBibl",
        markup: "<listBibl><bibl>Meier</bibl>\n(\n<bibl>Briefe</bibl></listBibl>",
        overrides: no_overrides,
        words: &["Meier", "(", "Briefe"],
        page_words: &["Meier(Briefe"],
    },
    Fixture {
        name: "punctuation opening the text after an entry",
        target: "listBibl",
        markup: "<listBibl><bibl>Meier</bibl>\n(Briefe</listBibl>",
        overrides: no_overrides,
        words: &["Meier", "(Briefe"],
        page_words: &["Meier(Briefe"],
    },
    Fixture {
        name: "a deletion of words followed by a word",
        target: "head",
        markup: "<head><del>\n<w>zu</w>\n<w>einer</w>\n</del>\n<w>grossen</w></head>",
        overrides: no_overrides,
        words: &["zu", "einer", "grossen"],
        page_words: &["zu", "einer", "grossen"],
    },
    Fixture {
        name: "preserved space and a line break",
        target: "l",
        markup: "<l xml:space=\"preserve\"><hi>Werth</hi> \n<lb/>dieser   Welt</l>",
        overrides: no_overrides,
        words: &["Werth", "dieser", "Welt"],
        page_words: &["Werth", "dieser", "Welt"],
    },
    Fixture {
        name: "a page and a column break inside a word",
        target: "head",
        markup: "<head>Rat\n<pb break=\"no\" n=\"2\"/>\nhaus und Hand\n<cb break=\"no\"/>\nschuh</head>",
        overrides: no_overrides,
        words: &["Rathaus", "und", "Handschuh"],
        page_words: &["Rathaus", "und", "Handschuh"],
    },
    Fixture {
        name: "children of a manuscript identifier",
        target: "msIdentifier",
        markup:
            "<msIdentifier>\n<repository>Zentralbibliothek Zurich</repository>\n<idno>43.813</idno>\n</msIdentifier>",
        overrides: no_overrides,
        words: &["Zentralbibliothek", "Zurich", "43.813"],
        page_words: &["Zentralbibliothek", "Zurich43.813"],
    },
    Fixture {
        name: "no space before a punctuation word",
        target: "head",
        markup: "<head><w>melden</w>\n<w>,</w>\n<w>dann</w></head>",
        overrides: no_space_before_punctuation,
        words: &["melden,", "dann"],
        page_words: &["melden,", "dann"],
    },
    Fixture {
        name: "a quotation's edge space moved out",
        target: "head",
        markup: "<head><quote>Narrethei </quote>gehöre</head>",
        overrides: quote_edges_out,
        words: &["Narrethei", "gehöre"],
        page_words: &["Narrethei", "gehöre"],
    },
];

fn tei(markup: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{markup}</body></text></TEI>"#)
}

fn target(name: &str) -> Target {
    Target::ElementByOccurrence { name: name.into(), occurrence: Occurrence::First }
}

struct Project {
    dir: TempDir,
    db: IrDb,
    view: ViewId,
}

/// One view over a file per entry of `markups`, in that order, loaded under
/// `overrides`, with a label generator and sort preset reading `element`'s
/// text and one text field over `element`; routed, with page setup.
fn project(markups: &[&str], overrides: Vec<SpacingOverride>, element: &str) -> Project {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.set_whitespace_config(&WhitespaceConfig { overrides, ..WhitespaceConfig::default() })
        .expect("whitespace config");
    let view = db.ensure_view("V").expect("view");
    for (i, markup) in markups.iter().enumerate() {
        let path = format!("{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &tei(markup), &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    let generator = LabelGenerator {
        parts: vec![LabelPart::ElementText { target: target(element), regex: None }],
        ..Default::default()
    };
    let preset = ChunkSortPreset {
        keys: vec![SortKey::ElementText {
            target: target(element),
            regex: None,
            direction: Direction::Asc,
        }],
    };
    let field = format!(
        r#"[{{"id":"f","name":"F","type":"text","element":"{element}","value":"text",
        "filterable":false,"sortable":false,"shown":true}}]"#
    );
    db.with_lifecycle_tx(|tx| {
        view_config::set(tx, view, &ViewConfigKey::ViewLabelGenerator, &generator)?;
        view_config::set(tx, view, &ViewConfigKey::ViewChunkSortPreset, &preset)?;
        tx.conn().execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'finder.fields', ?2)",
            rusqlite::params![view.0, field],
        )?;
        Ok(())
    })
    .expect("configure");
    let conn = Connection::open(dir.path().join(".tei-ir.sqlite")).unwrap();
    rebuild_route_map_in_conn(&conn, view).expect("route map");
    let spec = view_spec::materialize(&conn, view).expect("spec");
    materialise_chunk_labels_in_conn(&conn, &spec).expect("labels");
    materialise_chunk_orders_in_conn(&conn, &spec).expect("orders");
    drop(conn);
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .expect("page setup");
    Project { dir, db, view }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// The text of the page of the first unit: its HTML without tags.
fn page(p: &Project) -> Vec<String> {
    let html = p.db.render_html_for_chunk(p.view, 0).expect("render");
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    words(&text)
}

fn label(p: &Project) -> Vec<String> {
    let conn = Connection::open(p.dir.path().join(".tei-ir.sqlite")).unwrap();
    let stored = chunk_labels::read_for_view(&conn, p.view).unwrap();
    let chunks = list_route_map_for_conn(&conn, p.view).unwrap();
    words(&stored[&chunks[0].root_node_id.0])
}

fn field_value(p: &mut Project) -> Vec<String> {
    fields_index::build(&mut p.db, |_| {}).expect("build fields");
    let view = p.view;
    let rows =
        p.db.with_lifecycle_tx(|tx| fields_index::read_view(tx.conn(), view))
            .expect("read fields");
    assert_eq!(rows.units[0].values.len(), 1);
    words(&rows.units[0].values[0].value)
}

/// The tokens of the first search string of the view.
fn search_tokens(p: &mut Project) -> Vec<String> {
    let view = p.view;
    p.db.with_lifecycle_tx(|tx| {
        let mut first: Option<Vec<String>> = None;
        for_each_search_string(
            tx.conn(),
            view,
            &SearchProfile::default_profile(),
            &mut AncestorSets::default(),
            &mut WindowSets::default(),
            |s| {
                first.get_or_insert_with(|| s.tokens.iter().map(|t| t.case_form.clone()).collect());
                Ok::<(), IrError>(())
            },
        )?;
        Ok(first.unwrap_or_default())
    })
    .expect("search strings")
}

/// The snippet of the only unit found by `input`.
fn snippet(p: &mut Project, input: &str) -> Vec<String> {
    search_index::build(&mut p.db, |_| {}).expect("search index");
    let switches = Switches {
        form: Form::Normalized,
        case: Case::Insensitive,
        fuzzy: false,
    };
    let found =
        p.db.with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            let deadline = Instant::now() + BUDGET;
            let matched = match search(conn, &vocab, &profile, input, switches, None, None, deadline).expect("search") {
                SearchOutcome::Matched { words, .. } => words,
                other => panic!("{input}: {other:?}"),
            };
            let r = results(conn, switches.form, &matched, Listing::Overview, None, deadline)
                .expect("results")
                .expect("within the budget");
            Ok(r.views
                .iter()
                .flat_map(|v| &v.listings)
                .find(|s| s.id == "units")
                .map(|s| s.shown().into_iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default())
        })
        .expect("tx");
    assert_eq!(found.len(), 1, "{input}");
    words(&found[0].snippet.as_ref().expect("a snippet").text)
}

/// The chunk (document) positions of two units of one element, in sort
/// order.
fn sorted(markups: &[&str], overrides: Vec<SpacingOverride>, element: &str) -> Vec<usize> {
    let p = project(markups, overrides, element);
    let conn = Connection::open(p.dir.path().join(".tei-ir.sqlite")).unwrap();
    let orders = chunk_orders::read_for_view(&conn, p.view).unwrap();
    let chunks = list_route_map_for_conn(&conn, p.view).unwrap();
    let mut by_order: Vec<(i64, usize)> =
        chunks.iter().enumerate().map(|(i, c)| (orders[&c.root_node_id.0], i)).collect();
    by_order.sort();
    by_order.into_iter().map(|(_, i)| i).collect()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// `words` as the search tokenizer splits them: at every character that is
/// not a letter or a digit.
fn tokenized(words: &[String]) -> Vec<String> {
    words
        .iter()
        .flat_map(|w| w.split(|c: char| !c.is_alphanumeric()))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// A unit whose element holds `words` as one text, spaced as the label
/// reads them.
fn plain(f: &Fixture) -> String {
    format!("<{0}>{1}</{0}>", f.target, f.words.join(" "))
}

#[test]
fn every_reader_reads_the_same_words() {
    for f in FIXTURES {
        let mut p = project(&[f.markup], (f.overrides)(), f.target);
        let expected = strs(f.words);
        assert_eq!(page(&p), strs(f.page_words), "{}: the page", f.name);
        assert_eq!(label(&p), expected, "{}: the label", f.name);
        assert_eq!(field_value(&mut p), expected, "{}: the table value", f.name);
        assert_eq!(search_tokens(&mut p), tokenized(&expected), "{}: the search tokens", f.name);
        let first = f.words[0].trim_matches(|c: char| !c.is_alphanumeric());
        assert_eq!(snippet(&mut p, &first.to_lowercase()), expected, "{}: the snippet", f.name);
    }
}

#[test]
fn a_sort_key_reads_the_same_words_as_the_label() {
    for f in FIXTURES {
        let spaced = plain(f);
        // Equal keys keep document order, whichever unit comes first.
        assert_eq!(
            sorted(&[f.markup, &spaced], (f.overrides)(), f.target),
            [0, 1],
            "{}: the fixture first",
            f.name
        );
        assert_eq!(
            sorted(&[&spaced, f.markup], (f.overrides)(), f.target),
            [0, 1],
            "{}: the fixture second",
            f.name
        );
    }
}
