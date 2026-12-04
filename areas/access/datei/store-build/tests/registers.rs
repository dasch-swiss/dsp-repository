//! Registers: a `#ID` resolves into the declared register files when its
//! own file holds no such id, a local copy stands for the register entity
//! with its id, and every case the project cannot decide resolves to
//! nothing and is reported.

use datei_store_build::ir::registers::{self, CopyKind, Register};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{config_doc, IrDb, NodeId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use tempfile::TempDir;

/// A letter: its `particDesc` repeats FOLLEN, its text points at FOLLEN
/// (own file), ONLYREG (in the register only), AMB (in two registers),
/// DUP (twice in one register), and at A and B in one pointer.
const LETTER: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><profileDesc><particDesc><listPerson>
  <person xml:id="FOLLEN"><persName>Follen</persName></person>
  <person xml:id="NOREG"><persName>Nobody</persName></person>
</listPerson></particDesc></profileDesc></teiHeader><text><body><p>
  <persName xml:id="m1" ref="#FOLLEN">Follen</persName>
  <persName xml:id="m2" ref="#ONLYREG">Only</persName>
  <persName xml:id="m3" ref="#AMB">Amb</persName>
  <persName xml:id="m4" ref="#DUP">Dup</persName>
  <persName xml:id="m5" ref="#FOLLEN #ONLYREG">Both</persName>
</p></body></text></TEI>"##;

/// Another file with a `person` outside any `particDesc`, carrying a
/// register id: not a declared copy.
const OTHER: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>
  <listPerson><person xml:id="FOLLEN"><persName>Not a copy</persName></person></listPerson>
  <p><persName xml:id="o1" ref="#FOLLEN">Follen</persName></p>
</body></text></TEI>"##;

const PERSONS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPerson>
  <person xml:id="FOLLEN"><persName>Follen</persName></person>
  <person xml:id="ONLYREG"><persName>Only</persName></person>
  <person xml:id="AMB"><persName>Amb</persName></person>
  <person xml:id="DUP"><persName>Dup 1</persName></person>
  <person xml:id="DUP"><persName>Dup 2</persName></person>
</listPerson></body></text></TEI>"##;

const PLACES: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><listPlace>
  <place xml:id="AMB"><placeName>Amb</placeName></place>
</listPlace></body></text></TEI>"##;

const EMPTY: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p/></body></text></TEI>"##;

fn load(db: &mut IrDb, path: &str, tei: &str) {
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(path).unwrap(),
            path,
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
}

fn copies() -> Vec<CopyKind> {
    vec![CopyKind { element: "person".into(), within: Some("particDesc".into()) }]
}

/// The project: letter, other file, persons and places registers, an
/// empty register; registers declared and pointers resolved.
fn project(declared: &[(&str, Vec<CopyKind>)]) -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    load(&mut db, "letter.xml", LETTER);
    load(&mut db, "other.xml", OTHER);
    load(&mut db, "reg/persons.xml", PERSONS);
    load(&mut db, "reg/places.xml", PLACES);
    load(&mut db, "reg/empty.xml", EMPTY);
    let regs: Vec<Register> = declared
        .iter()
        .map(|(file, copies)| Register {
            file: file.to_string(),
            view: "personen".into(),
            copies: copies.clone(),
        })
        .collect();
    db.with_lifecycle_tx(|tx| registers::write(tx.conn(), &regs)).expect("write");
    db.rebuild_after_pointer_config_change().expect("resolve");
    (dir, db)
}

fn node(db: &mut IrDb, file: &str, xml_id: &str) -> i64 {
    db.with_lifecycle_tx(|tx| {
        Ok(tx.conn().query_row(
            "SELECT n.id FROM nodes n JOIN source_files f ON f.id = n.source_file_id \
             WHERE f.original_path = ?1 AND n.xml_id = ?2",
            [file, xml_id],
            |r| r.get(0),
        )?)
    })
    .expect("node")
}

/// The edges of `source` (an `xml:id` in the letter): (target, reason).
fn edges(db: &mut IrDb, file: &str, source: &str) -> Vec<(Option<i64>, Option<String>)> {
    let source = node(db, file, source);
    db.with_lifecycle_tx(|tx| {
        let mut stmt = tx.conn().prepare(
            "SELECT target_node_id, unresolved_reason FROM ref_edges \
             WHERE source_node_id = ?1 ORDER BY position",
        )?;
        let rows = stmt
            .query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("edges")
}

fn both() -> Vec<(&'static str, Vec<CopyKind>)> {
    vec![("reg/persons.xml", copies()), ("reg/places.xml", Vec::new())]
}

#[test]
fn an_id_absent_from_its_own_file_resolves_into_a_register() {
    let (_dir, mut db) = project(&both());
    let onlyreg = node(&mut db, "reg/persons.xml", "ONLYREG");
    assert_eq!(edges(&mut db, "letter.xml", "m2"), [(Some(onlyreg), None)]);
}

#[test]
fn the_own_file_wins_over_a_register() {
    let (_dir, mut db) = project(&both());
    let copy = node(&mut db, "letter.xml", "FOLLEN");
    assert_eq!(edges(&mut db, "letter.xml", "m1"), [(Some(copy), None)]);
}

#[test]
fn an_id_held_more_than_once_is_ambiguous() {
    let (_dir, mut db) = project(&both());
    let ambiguous = Some("ambiguous_register".to_string());
    // In two registers, and twice in one.
    assert_eq!(edges(&mut db, "letter.xml", "m3"), [(None, ambiguous.clone())]);
    assert_eq!(edges(&mut db, "letter.xml", "m4"), [(None, ambiguous)]);
}

#[test]
fn a_pointer_to_a_declared_copy_is_an_occurrence_of_the_register_entity() {
    let (_dir, mut db) = project(&both());
    let entity = NodeId(node(&mut db, "reg/persons.xml", "FOLLEN"));
    let m1 = NodeId(node(&mut db, "letter.xml", "m1"));
    let m5 = NodeId(node(&mut db, "letter.xml", "m5"));
    let occurrences = db
        .with_lifecycle_tx(|tx| {
            registers::occurrences_of(tx.conn(), &registers::Registers::load(tx.conn())?, &[entity])
                .map(|mut o| o.remove(&entity).unwrap_or_default())
        })
        .expect("occurrences");
    // `other.xml`'s person carries the id outside a `particDesc`: no copy,
    // so its pointer `o1` is no occurrence.
    assert_eq!(occurrences, [m1, m5]);
}

#[test]
fn a_copy_kind_without_within_takes_every_such_element() {
    let (_dir, mut db) = project(&[("reg/persons.xml", vec![CopyKind { element: "person".into(), within: None }])]);
    let entity = NodeId(node(&mut db, "reg/persons.xml", "FOLLEN"));
    let o1 = NodeId(node(&mut db, "other.xml", "o1"));
    let occurrences = db
        .with_lifecycle_tx(|tx| {
            registers::occurrences_of(tx.conn(), &registers::Registers::load(tx.conn())?, &[entity])
                .map(|mut o| o.remove(&entity).unwrap_or_default())
        })
        .expect("occurrences");
    assert!(occurrences.contains(&o1));
}

#[test]
fn a_pointer_with_two_tokens_is_an_occurrence_of_each() {
    let (_dir, mut db) = project(&both());
    let m5 = NodeId(node(&mut db, "letter.xml", "m5"));
    for id in ["FOLLEN", "ONLYREG"] {
        let entity = NodeId(node(&mut db, "reg/persons.xml", id));
        let occurrences = db
            .with_lifecycle_tx(|tx| {
                registers::occurrences_of(tx.conn(), &registers::Registers::load(tx.conn())?, &[entity])
                    .map(|mut o| o.remove(&entity).unwrap_or_default())
            })
            .expect("occurrences");
        assert!(occurrences.contains(&m5), "{id}");
    }
}

#[test]
fn the_report_names_missing_and_empty_registers_and_unmatched_copies() {
    let (_dir, mut db) = project(&[
        ("reg/persons.xml", copies()),
        ("reg/places.xml", Vec::new()),
        ("reg/empty.xml", Vec::new()),
        ("reg/absent.xml", Vec::new()),
    ]);
    let report = db.with_lifecycle_tx(|tx| registers::report(tx.conn())).expect("report");
    let persons = &report.registers[0];
    assert_eq!(
        (persons.copies_matched, persons.copies_unmatched, persons.copies_ambiguous),
        (1, 1, 0),
        "FOLLEN matches, NOREG has no register entry"
    );
    assert_eq!(report.registers[2].entities, 0);
    assert!(report.registers[3].missing);
    assert_eq!(report.ambiguous_pointers, 2);
    // The other registers still resolve.
    let onlyreg = node(&mut db, "reg/persons.xml", "ONLYREG");
    assert_eq!(edges(&mut db, "letter.xml", "m2"), [(Some(onlyreg), None)]);
}

#[test]
fn without_registers_a_foreign_id_stays_unresolved() {
    let (_dir, mut db) = project(&[]);
    assert_eq!(edges(&mut db, "letter.xml", "m2"), [(None, Some("no_xml_id".to_string()))]);
}

#[test]
fn registers_travel_with_the_configuration_document() {
    let (_dir, mut db) = project(&[]);
    let view = db.ensure_view("Personen").expect("view");
    let slug = db.with_lifecycle_tx(|tx| Ok(support::slug(tx.conn(), view))).expect("slug");
    let mut doc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "p"))
        .expect("export");
    doc.project.registers = vec![Register { file: "reg/persons.xml".into(), view: slug, copies: copies() }];
    // Through TOML, as applying a configuration document reads it.
    let doc: config_doc::ConfigDoc = toml::from_str(&toml::to_string(&doc).expect("to toml")).expect("from toml");
    db.with_lifecycle_tx(|tx| {
        config_doc::apply_config(tx, "p", &doc)?;
        datei_store_build::pipeline::rebuild_project_derived(tx)
    })
    .expect("apply");
    let onlyreg = node(&mut db, "reg/persons.xml", "ONLYREG");
    assert_eq!(edges(&mut db, "letter.xml", "m2"), [(Some(onlyreg), None)]);
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "p"))
        .expect("export");
    assert_eq!(exported.project.registers, doc.project.registers);

    // A document without registers clears them.
    let mut cleared = exported.clone();
    cleared.project.registers.clear();
    db.with_lifecycle_tx(|tx| {
        config_doc::apply_config(tx, "p", &cleared)?;
        datei_store_build::pipeline::rebuild_project_derived(tx)
    })
    .expect("apply");
    assert_eq!(edges(&mut db, "letter.xml", "m2"), [(None, Some("no_xml_id".to_string()))]);
}

#[test]
fn a_declaration_the_project_cannot_hold_is_refused() {
    let register = |file: &str, view: &str, element: &str| Register {
        file: file.into(),
        view: view.into(),
        copies: vec![CopyKind { element: element.into(), within: None }],
    };
    let views = ["personen"];
    for (case, regs) in [
        ("no file", vec![register(" ", "personen", "person")]),
        ("unknown view", vec![register("a.xml", "orte", "person")]),
        ("no copy element", vec![register("a.xml", "personen", " ")]),
        (
            "declared twice",
            vec![
                register("a.xml", "personen", "person"),
                register("a.xml", "personen", "person"),
            ],
        ),
    ] {
        assert!(registers::validate(&regs, &views).is_err(), "{case}");
    }
    assert!(registers::validate(&[register("a.xml", "personen", "person")], &views).is_ok());
}
