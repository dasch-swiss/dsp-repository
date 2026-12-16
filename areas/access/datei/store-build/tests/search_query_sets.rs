//! `search_query::results` for configured result sets against built
//! indexes: the worked examples (Bibles, Keller, Parzival), an entity
//! containing segments, an entity inside a segment (also below an entity
//! of the same set), nested entities of one set, partial coverage (a word or
//! phrase across an entity boundary), AND across readings, the ancestor
//! condition, labels and the AND per segment of "Other passages".

use std::time::Instant;

use datei_store_build::ir::search_query::{
    results, search, Case, Form, Listing, Results, SearchOutcome, Switches, Vocabulary, BUDGET,
};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{search_index, IrDb};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use support::Shown;
use tempfile::TempDir;

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};

/// One view, chunked per file, over `files` (TEI bodies), indexed, with
/// `sets` as its `search.result_sets`.
fn indexed(files: &[&str], sets: &str) -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| support::choices_as_readings(tx.conn()))
        .expect("choice readings");
    let view = db.ensure_view("Edition").expect("view");
    for (i, body) in files.iter().enumerate() {
        let path = format!("{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&path).unwrap(),
                &path,
                ViewFileKind::Tei,
            )
            .expect("register");
        let tei =
            format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#);
        db.load_source_file(sf, &tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
    }
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    search_index::build(&mut db, |_| {}).expect("build");
    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'search.result_sets', ?2)",
            rusqlite::params![view.0, sets],
        )?;
        Ok(())
    })
    .expect("sets");
    (dir, db)
}

fn overview(db: &mut IrDb, input: &str) -> Results {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
        let vocab = Vocabulary::load(conn).expect("load").expect("built");
        let deadline = Instant::now() + BUDGET;
        let words = match search(conn, &vocab, &profile, input, NORM, None, None, deadline).expect("search") {
            SearchOutcome::Matched { words, .. } => words,
            other => panic!("{input}: {other:?}"),
        };
        Ok(
            results(conn, NORM.form, &words, Listing::Overview, None, &Default::default(), deadline)
                .expect("results")
                .expect("within the budget"),
        )
    })
    .expect("tx")
}

/// The entries of set `id` as text (`ListingResults::entry_text`); empty when
/// the set is not listed.
fn entries(db: &mut IrDb, input: &str, id: &str) -> Vec<String> {
    let r = overview(db, input);
    let Some(set) = r.views.iter().flat_map(|v| &v.listings).find(|s| s.id == id) else {
        return Vec::new();
    };
    assert_eq!(set.total, set.shown().len());
    set.shown().into_iter().map(|e| set.entry_text(e)).collect()
}

#[test]
fn an_entity_containing_segments_is_listed_when_every_word_occurs_in_it() {
    let letters = r#"[{"id":"letters","name":"Letters","element":"div",
        "attr":{"name":"type","equals":"letter"},"label":{"attribute":"xml:id"}}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<div type="letter" xml:id="l1"><p>rot</p><p>blau</p></div>
               <div type="letter" xml:id="l2"><p>rot</p></div>
               <div type="note"><p>rot blau</p></div>"#],
        letters,
    );
    assert_eq!(entries(&mut db, "rot blau", "letters"), ["l1", "other: Chunk 1"]);
    assert_eq!(entries(&mut db, "rot", "letters"), ["l1", "l2", "other: Chunk 1"]);
    assert_eq!(entries(&mut db, "blau", "letters"), ["l1", "other: Chunk 1"]);
}

#[test]
fn an_entity_inside_a_segment_is_listed_only_where_it_holds_the_words() {
    let persons = r#"[{"id":"persons","name":"Persons","element":"persName"}]"#;
    let (_dir, mut db) = indexed(
        &[
            r#"<p><persName>Hans Rot</persName> und <persName>Fritz</persName> blau</p>
             <p>Fritz <persName>Hans</persName></p>"#,
        ],
        persons,
    );
    assert_eq!(entries(&mut db, "hans", "persons"), ["persName #1", "persName #3"]);
    assert_eq!(entries(&mut db, "hans rot", "persons"), ["persName #1"]);
    assert_eq!(entries(&mut db, "fritz", "persons"), ["persName #2", "other: Chunk 1"]);
    // A word inside a person and one outside it: neither the person nor
    // the paragraph holds both outside.
    assert!(entries(&mut db, "hans blau", "persons").is_empty());
}

#[test]
fn nested_entities_of_one_set_are_evaluated_independently() {
    let chapters = r#"[{"id":"chapters","name":"Chapters","element":"div"}]"#;
    let (_dir, mut db) = indexed(&[r#"<div><div><p>rot</p></div><p>blau</p></div>"#], chapters);
    assert_eq!(entries(&mut db, "rot blau", "chapters"), ["div #1"]);
    assert_eq!(entries(&mut db, "rot", "chapters"), ["div #1", "div #2"]);
}

#[test]
fn other_passages_list_a_segment_holding_every_word_outside_the_entities() {
    let letters = r#"[{"id":"letters","name":"Letters","element":"div"}]"#;
    let (_dir, mut db) = indexed(
        &[
            r#"<div><p>rot</p></div><p>blau</p>"#,
            r#"<p>rot</p><p>blau</p><p>blau rot</p>"#,
        ],
        letters,
    );
    assert_eq!(entries(&mut db, "rot blau", "letters"), ["other: Chunk 2"]);
    assert_eq!(
        entries(&mut db, "blau", "letters"),
        ["other: Chunk 1", "other: Chunk 2", "other: Chunk 2"]
    );
}

#[test]
fn an_entity_inside_a_segment_is_found_below_an_entity_of_the_same_set() {
    let segs = r#"[{"id":"segs","name":"Segs","element":"seg","label":{"attribute":"n"}}]"#;
    let (_dir, mut db) = indexed(&[r#"<seg n="a"><p>rot <seg n="b">blau</seg></p></seg>"#], segs);
    assert_eq!(entries(&mut db, "blau", "segs"), ["a", "b"]);
    assert_eq!(entries(&mut db, "rot", "segs"), ["a"]);
    assert_eq!(entries(&mut db, "rot blau", "segs"), ["a"]);
}

#[test]
fn an_entity_lies_below_its_ancestor_element() {
    let persons = r#"[{"id":"persons","name":"Persons","element":"persName","ancestor":"quote"}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<p><persName>Hans</persName> <quote><persName>Hans</persName></quote></p>"#],
        persons,
    );
    // The person outside `quote` is no entity, so it is not counted.
    assert_eq!(entries(&mut db, "hans", "persons"), ["persName #1", "other: Chunk 1"]);
}

#[test]
fn a_child_label_keeps_the_whitespace_load_dropped_between_its_text_runs() {
    let persons = r#"[{"id":"persons","name":"Persons","element":"persName","label":{"child":"reg"}}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<p><persName><reg>
               <forename>Hans</forename>
               <surname>Rot</surname>
             </reg></persName></p>"#],
        persons,
    );
    assert_eq!(entries(&mut db, "hans", "persons"), ["Hans Rot"]);
}

#[test]
fn a_row_of_loose_text_is_placed_by_its_document_range() {
    let letters = r#"[{"id":"letters","name":"Letters","element":"div",
        "attr":{"name":"type","equals":"letter"},"label":{"attribute":"xml:id"}}]"#;
    let (_dir, mut db) = indexed(&[r#"<div type="letter" xml:id="l1">rot blau</div>"#, "rot blau"], letters);
    let loose: i64 = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT count(*) FROM search_segments WHERE anchor_node_id IS NULL", [], |r| {
                    r.get(0)
                })?)
        })
        .expect("count");
    assert_eq!(loose, 2);
    assert_eq!(entries(&mut db, "rot blau", "letters"), ["l1", "other: Chunk 2"]);
}

#[test]
fn a_row_across_an_entity_boundary_places_each_occurrence() {
    let persons = r#"[{"id":"persons","name":"Persons","element":"persName"}]"#;
    let (_dir, mut db) = indexed(
        &[
            r#"<p>rot <persName>Hans</persName></p>"#,
            r#"<persName>Fritz</persName> blau"#,
        ],
        persons,
    );
    assert_eq!(entries(&mut db, "hans", "persons"), ["persName #1"]);
    assert_eq!(entries(&mut db, "rot", "persons"), ["other: Chunk 1"]);
    assert_eq!(entries(&mut db, "fritz", "persons"), ["persName #1"]);
    assert_eq!(entries(&mut db, "blau", "persons"), ["other: Chunk 2"]);
}

const BIBLE_SETS: &str = r#"[
    {"id":"books","name":"Books","element":"div",
     "attr":{"name":"type","equals":"book"},"label":{"attribute":"ana"}},
    {"id":"chapters","name":"Chapters","element":"div",
     "attr":{"name":"type","equals":"chapter"},"label":{"attribute":"xml:id"}},
    {"id":"verses","name":"Verses","element":"ab",
     "attr":{"name":"type","equals":"verse"},"label":{"attribute":"xml:id"},
     "line_break":" / "}]"#;

/// Modelled on `testcorpora/bibles/1553.xml`.
const BIBLE: &str = r#"<div type="book" xml:id="GEN" ana="GENESIS">
  <div type="chapter" xml:id="GEN.1" n="1">
    <ab type="verse" xml:id="GEN.1.1" n="1"><lb n="N001"/><hi rend="OrnamentalCapLetter">E</hi>n
      prinçipio crió el Dio a los çielos y a la tier<lb break="no" n="N004"/>ra.</ab><ab
      type="verse" xml:id="GEN.1.2" n="2"> Y la tierra era vazia y vana: y escuridad sobre
      façes de abysmo: y espiri<lb break="no" n="N009"/>to del Dio se movia
      <metamark>*</metamark> sobre façes de las aguas.</ab>
  </div>
  <div type="chapter" xml:id="GEN.2" n="2">
    <ab type="verse" xml:id="GEN.2.1" n="1">Y fueron acabados los çielos y la tierra</ab>
  </div>
</div>
<div type="book" xml:id="EXO" ana="EXODUS">
  <div type="chapter" xml:id="EXO.1" n="1">
    <ab type="verse" xml:id="EXO.1.1" n="1">Y estos los nombres de hijos de Israel</ab>
  </div>
</div>"#;

#[test]
fn bibles_books_chapters_and_verses_overlap() {
    let (_dir, mut db) = indexed(&[BIBLE], BIBLE_SETS);
    assert_eq!(entries(&mut db, "abysmo", "books"), ["GENESIS"]);
    assert_eq!(entries(&mut db, "abysmo", "chapters"), ["GEN.1"]);
    assert_eq!(entries(&mut db, "abysmo", "verses"), ["GEN.1.2"]);
    assert_eq!(entries(&mut db, "tierra", "verses"), ["GEN.1.1", "GEN.1.2", "GEN.2.1"]);
    assert_eq!(entries(&mut db, "tierra", "chapters"), ["GEN.1", "GEN.2"]);
    assert_eq!(entries(&mut db, "espirito", "verses"), ["GEN.1.2"]);
    assert_eq!(entries(&mut db, "hijos", "books"), ["EXODUS"], "a book is an entity of its own");
}

#[test]
fn two_words_in_two_verses_list_their_chapter_and_neither_verse() {
    let (_dir, mut db) = indexed(&[BIBLE], BIBLE_SETS);
    assert_eq!(entries(&mut db, "prinçipio abysmo", "chapters"), ["GEN.1"]);
    assert!(entries(&mut db, "prinçipio abysmo", "verses").is_empty());
    assert_eq!(entries(&mut db, "abysmo aguas", "verses"), ["GEN.1.2"]);
    assert_eq!(entries(&mut db, "abysmo aguas", "chapters"), ["GEN.1"]);
    assert_eq!(entries(&mut db, "abysmo hijos", "books"), Vec::<String>::new());
}

#[test]
fn keller_letters_and_two_persons_in_one_paragraph() {
    let sets = r#"[
        {"id":"letters","name":"Letters","element":"div",
         "attr":{"name":"type","equals":"letter"},"label":{"child":"head"}},
        {"id":"persons","name":"Persons","element":"persName","label":{"attribute":"ref"}}]"#;
    let (_dir, mut db) = indexed(
        &[r##"<div type="letter" xml:id="GK0001">
            <head>Gottfried Keller an Elisabeth Keller 18.01.1842</head>
            <p>Liebe Mutter! Grüße an <persName ref="#KELLER.E">Elisabeth Keller</persName>
               und <persName ref="#KELLER.R">Regula Keller</persName> von mir.</p>
          </div>"##],
        sets,
    );
    assert_eq!(
        entries(&mut db, "keller", "letters"),
        ["Gottfried Keller an Elisabeth Keller 18.01.1842"]
    );
    assert_eq!(
        entries(&mut db, "keller", "persons"),
        ["#KELLER.E", "#KELLER.R", "other: Chunk 1"]
    );
    assert_eq!(entries(&mut db, "regula", "persons"), ["#KELLER.R"]);
    assert_eq!(entries(&mut db, "mutter regula", "persons"), Vec::<String>::new());
    assert_eq!(
        entries(&mut db, "mutter regula", "letters"),
        ["Gottfried Keller an Elisabeth Keller 18.01.1842"]
    );
}

#[test]
fn parzival_lines_and_initials_inside_lines() {
    let sets = r#"[
        {"id":"lines","name":"Lines","element":"l","label":{"attribute":"xml:id"}},
        {"id":"initials","name":"Initials","element":"seg",
         "attr":{"name":"type","equals":"Initiale"},"label":{"attribute":"subtype"}}]"#;
    // Modelled on `testcorpora/parzival-witnesses/d.xml`.
    let (_dir, mut db) = indexed(
        &[r##"<lg>
            <l xml:id="d_1.01"><seg type="Initiale" subtype="Prachtinitiale" n="14">I</seg>ST
              zwiuel h<choice>
                <am>̉</am>
                <ex>er</ex>
              </choice>zen nahgebur</l>
            <note resp="#MiGe_Gegenleser" target="#d_1.01"><ref><seg type="Initiale"
              subtype="Prachtinitiale" n="14">I</seg></ref>: Bildinitiale.</note>
            <l xml:id="d_1.02">daz muͦz der ſele werden ſur</l>
            <l xml:id="d_1.03"><seg type="Initiale" subtype="Majuskel">Iſt</seg> ſwa ſich
              parrieret.</l>
          </lg>"##],
        sets,
    );
    assert_eq!(entries(&mut db, "ist", "lines"), ["d_1.01", "d_1.03"]);
    // A word touching an initial lists it, also when the initial holds
    // only its first letter.
    assert_eq!(entries(&mut db, "ist", "initials"), ["Prachtinitiale", "Majuskel"]);
    assert_eq!(entries(&mut db, "zwiuel", "initials"), ["other: Chunk 1"]);
    // AND per entity: "zwiuel" touches no initial.
    assert!(entries(&mut db, "ist zwiuel", "initials").is_empty());
    assert_eq!(entries(&mut db, "ist zwiuel", "lines"), ["d_1.01"]);
    assert_eq!(entries(&mut db, "herzen", "lines"), ["d_1.01"]);
    assert_eq!(entries(&mut db, "bildinitiale", "lines"), Vec::<String>::new());
}

#[test]
fn words_in_two_readings_of_one_entity_list_it() {
    let sets = r#"[
        {"id":"lines","name":"Lines","element":"l","label":{"attribute":"n"}},
        {"id":"persons","name":"Persons","element":"persName"}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<l n="1"><choice><orig>vnd</orig><reg>und</reg></choice> sus</l>
             <l n="2">rot <persName>Hans <app><lem>vnd</lem><rdg>und</rdg></app>
               Grete</persName></l>"#],
        sets,
    );
    assert_eq!(entries(&mut db, "vnd und", "lines"), ["1", "2"]);
    // Line 1 holds no person: its segment is in "Other passages".
    assert_eq!(entries(&mut db, "vnd und", "persons"), ["persName #1", "other: Chunk 1"]);
    assert_eq!(entries(&mut db, "sus und", "lines"), ["1"]);
}

#[test]
fn labels_read_the_first_reading_without_omitted_elements_and_source_ids() {
    let sets = r#"[
        {"id":"letters","name":"Letters","element":"div",
         "attr":{"name":"type","equals":"letter"},"label":{"child":"head"}},
        {"id":"ids","name":"Ids","element":"div",
         "attr":{"name":"xml:id","equals":"l1"},"label":{"attribute":"xml:id"}},
        {"id":"plain","name":"Plain","element":"div",
         "attr":{"name":"type","equals":"letter"}}]"#;
    let long = "a".repeat(300);
    let (_dir, mut db) = indexed(
        &[&format!(
            r#"<div type="note"><p>rot</p></div>
               <div type="letter" xml:id="l1"><head>Brief an <choice>
                   <sic>Muter</sic>
                   <corr>Mutter</corr>
                 </choice><note>vgl. Anm.</note> 1842</head><p>rot</p></div>
               <div type="letter" xml:id="l1"><head>{long}</head><p>rot</p></div>
               <div type="letter" xml:id="l2"><p>rot</p></div>"#
        )],
        sets,
    );
    let letters = entries(&mut db, "rot", "letters");
    assert_eq!(letters[0], "Brief an Muter 1842");
    assert_eq!(letters[1], "a".repeat(200), "a child label stops at 200");
    assert_eq!(letters[2], "div #3", "no head: the element and its ordinal");
    assert_eq!(&letters[3..], ["other: Chunk 1"]);
    assert_eq!(entries(&mut db, "rot", "ids"), ["l1", "l1", "other: Chunk 1", "other: Chunk 1"]);
    assert_eq!(
        entries(&mut db, "rot", "plain"),
        ["div #1", "div #2", "div #3", "other: Chunk 1"],
        "the ordinal counts the set's own entities"
    );
}

#[test]
fn a_phrase_across_an_entity_boundary_lists_the_entity() {
    let persons = r#"[{"id":"persons","name":"Persons","element":"persName"}]"#;
    let (_dir, mut db) = indexed(
        &[
            r#"<p>rot <persName>Hans</persName></p>"#,
            r#"<p>Grüße <persName>Gottfried Keller</persName> an Mutter</p>"#,
        ],
        persons,
    );
    assert_eq!(entries(&mut db, "\"rot hans\"", "persons"), ["persName #1"]);
    assert_eq!(entries(&mut db, "hans", "persons"), ["persName #1"]);
    assert_eq!(entries(&mut db, "\"keller an\"", "persons"), ["persName #1"]);
    assert_eq!(entries(&mut db, "\"an mutter\"", "persons"), ["other: Chunk 2"]);
}

#[test]
fn a_word_partly_inside_an_entity_lists_it() {
    let sets = r#"[
        {"id":"supplied","name":"Supplied","element":"supplied"},
        {"id":"sup","name":"Superscripts","element":"hi",
         "attr":{"name":"rend","equals":"superscript"}}]"#;
    let (_dir, mut db) = indexed(
        &[r#"<p><w>Verhäl<supplied>t</supplied>nisse</w> am
             <w>15<hi rend="superscript">t.</hi></w> Mai</p>"#],
        sets,
    );
    assert_eq!(entries(&mut db, "verhältnisse", "supplied"), ["supplied #1"]);
    assert_eq!(entries(&mut db, "verhältnisse", "sup"), ["other: Chunk 1"]);
    assert_eq!(entries(&mut db, "15t", "sup"), ["hi #1"]);
    assert_eq!(entries(&mut db, "mai", "sup"), ["other: Chunk 1"]);
}

#[test]
fn nested_entities_touched_in_part_are_evaluated_independently() {
    let segs = r#"[{"id":"segs","name":"Segs","element":"seg","label":{"attribute":"n"}}]"#;
    let (_dir, mut db) = indexed(&[r#"<p>ro<seg n="a">t bl<seg n="b">au</seg> gelb</seg> grün</p>"#], segs);
    assert_eq!(entries(&mut db, "rot", "segs"), ["a"]);
    assert_eq!(entries(&mut db, "blau", "segs"), ["a", "b"]);
    assert_eq!(entries(&mut db, "rot blau", "segs"), ["a"]);
    assert_eq!(entries(&mut db, "blau gelb", "segs"), ["a"]);
    assert_eq!(entries(&mut db, "grün", "segs"), ["other: Chunk 1"]);
    assert!(entries(&mut db, "rot grün", "segs").is_empty());
}

const CHOICE_HEAD: &str = r#"<div type="letter"><head>Der <choice>stray<corr>Brief</corr><am>x</am><sic>Breif</sic></choice> an <del>alten</del> Hans<note>n</note></head><p>rot</p></div>"#;

const HEAD_SETS: &str = r#"[{"id":"letters","name":"Letters","element":"div",
    "attr":{"name":"type","equals":"letter"},"label":{"child":"head"}}]"#;

#[test]
fn test_child_label_reads_the_first_form_in_document_order_under_a_stored_declaration() {
    let (_dir, mut db) = indexed(&[CHOICE_HEAD], HEAD_SETS);
    assert_eq!(entries(&mut db, "rot", "letters"), ["Der Brief an alten Hans"]);
}

#[test]
fn test_child_label_reads_the_first_form_in_document_order_under_the_tei_default() {
    let (_dir, mut db) = indexed(&[CHOICE_HEAD], HEAD_SETS);
    db.with_lifecycle_tx(|tx| {
        tx.conn()
            .execute("DELETE FROM project_meta WHERE key = 'realisations_json'", [])?;
        Ok(())
    })
    .expect("no stored declaration");
    assert_eq!(entries(&mut db, "rot", "letters"), ["Der Brief an alten Hans"]);
}

#[test]
fn test_child_label_reads_a_sic_before_its_corr_as_the_sic() {
    let head =
        r#"<div type="letter"><head><choice><sic>Breif</sic><corr>Brief</corr></choice> an</head><p>rot</p></div>"#;
    let (_dir, mut db) = indexed(&[head], HEAD_SETS);
    assert_eq!(entries(&mut db, "rot", "letters"), ["Breif an"]);
}
