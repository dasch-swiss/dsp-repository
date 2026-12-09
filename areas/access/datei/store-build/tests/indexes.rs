//! Index pages as configuration and as loaded: the declaration and its
//! refusals, the entities of a register, their labels, their order under
//! the collation, their initial groups and the name match.

use datei_store_build::ir::indexes::{self, Index, Initial, LabelPart, LabelSpec, LoadedIndex};
use datei_store_build::ir::registers::Register;
use datei_store_build::ir::search_result_sets::EntityCondition;
use datei_store_build::ir::search_strings::TextFolder;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

/// Persons in a scrambled document order: never the order the index shows.
const PERSONS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>
<listPerson>
  <person xml:id="ZOLA"><persName><forename>Émile</forename><surname>Zola</surname></persName></person>
  <person xml:id="AEBLI"><persName><forename>Hans</forename><surname>Äbli</surname></persName></person>
  <person xml:id="NOLABEL"><note>nothing to name</note></person>
  <person xml:id="AKADEMIE"><persName><surname>Akademie</surname></persName></person>
  <person xml:id="ADAM2"><persName><forename>Eva</forename><surname>Adam</surname></persName></person>
  <person xml:id="STRAUSS"><persName><forename>David</forename><surname>Strauß</surname></persName></person>
  <person xml:id="NUMBER"><persName><surname>1848er</surname></persName></person>
  <person xml:id="HETTNER"><persName><forename>Hermann</forename><surname>Hettner</surname></persName></person>
  <person xml:id="ADAM1"><persName><forename>Eva</forename><surname>Adam</surname></persName></person>
  <person xml:id="adler"><persName><forename>Karl</forename><surname>adler</surname></persName></person>
  <person xml:id="STRASSER"><persName><forename>Paul</forename><surname>Strasser</surname></persName></person>
  <person xml:id="DUP"><persName><surname>Dup</surname></persName></person>
  <person xml:id="DUP"><persName><surname>Dup</surname></persName></person>
  <place xml:id="ZURICH"><placeName>Zürich</placeName></place>
  <person xml:id="TWIN"><persName><surname>Twin</surname></persName></person>
  <place xml:id="TWIN"><placeName>Twin</placeName></place>
</listPerson>
</body></text></TEI>"##;

const FILE: &str = "reg/persons.xml";

fn register() -> Register {
    Register {
        file: FILE.into(),
        view: "personen".into(),
        copies: Vec::new(),
    }
}

fn index(collation: &str) -> Index {
    Index {
        id: "personen".into(),
        name: "Personen".into(),
        slug: "personen".into(),
        register: FILE.into(),
        entity: EntityCondition {
            element: "person".into(),
            attr: None,
            ancestor: None,
            ancestor_attr: None,
            label: None,
        },
        label: LabelSpec {
            parts: vec![
                LabelPart::Child("persName/surname".into()),
                LabelPart::Child("persName/forename".into()),
            ],
            separator: ", ".into(),
        },
        collation: collation.into(),
        page_size: 25,
        initials: true,
    }
}

fn loaded(collation: &str) -> LoadedIndex {
    loaded_with_folder(collation).0
}

/// [`loaded`] with the project's name folder.
fn loaded_with_folder(collation: &str) -> (LoadedIndex, TextFolder) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(FILE).unwrap(),
            FILE,
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, PERSONS, &ConflictMap::default()).expect("load");
    db.with_lifecycle_tx(|tx| {
        let profile = IrDb::get_search_profile_in_conn(tx.conn())?;
        let folder = TextFolder::new(&profile);
        let index = indexes::load(tx.conn(), &index(collation), sf.0, &profile, &folder)?;
        Ok((index, folder))
    })
    .expect("load")
}

fn labels(index: &LoadedIndex) -> Vec<Option<&str>> {
    index.entities.iter().map(|e| e.label.as_deref()).collect()
}

#[test]
fn entities_follow_the_collation_ties_in_document_order_unlabelled_last() {
    let index = loaded("de");
    assert_eq!(
        labels(&index),
        [
            Some("1848er"),
            Some("Äbli, Hans"),
            Some("Adam, Eva"),
            Some("Adam, Eva"),
            Some("adler, Karl"),
            Some("Akademie"),
            Some("Hettner, Hermann"),
            Some("Strasser, Paul"),
            Some("Strauß, David"),
            Some("Zola, Émile"),
            None,
        ]
    );
    // Equal labels keep document order; an id held twice is no entity; a
    // `place` is no `person`.
    let ids: Vec<&str> = index.entities.iter().map(|e| e.xml_id.as_str()).collect();
    assert_eq!(&ids[2..4], ["ADAM2", "ADAM1"]);
    // An id held twice in the file, even by another element, identifies
    // no entity.
    assert!(!ids.contains(&"DUP") && !ids.contains(&"ZURICH") && !ids.contains(&"TWIN"));
    assert_eq!(ids.last(), Some(&"NOLABEL"));
}

#[test]
fn initial_groups_come_from_the_collation() {
    let index = loaded("de");
    assert_eq!(
        index.groups,
        [
            Initial::NonLetter,
            Initial::Letter("A".into()),
            Initial::Letter("H".into()),
            Initial::Letter("S".into()),
            Initial::Letter("Z".into()),
        ]
    );
    let group_of = |id: &str| index.entities.iter().find(|e| e.xml_id == id).unwrap().group;
    assert_eq!(group_of("NUMBER"), Some(0));
    // Under `de`, Ä is an A.
    assert_eq!(group_of("AEBLI"), Some(1));
    assert_eq!(group_of("NOLABEL"), None);

    // Under `sv`, Ä is a letter of its own, after Z.
    let index = loaded("sv");
    let letters: Vec<&Initial> = index.groups.iter().collect();
    assert_eq!(letters.last(), Some(&&Initial::Letter("Ä".into())));
}

#[test]
fn a_typed_name_narrows_by_folded_token_prefixes() {
    let (index, folder) = loaded_with_folder("de");
    let narrowed = |name: &str| -> Vec<&str> {
        index
            .narrowed(None, &folder.fold(name))
            .iter()
            .map(|e| e.xml_id.as_str())
            .collect()
    };
    assert_eq!(narrowed("hett"), ["HETTNER"]);
    assert_eq!(narrowed("EMILE"), ["ZOLA"]);
    assert_eq!(narrowed("eva adam"), ["ADAM2", "ADAM1"]);
    assert!(narrowed("nobody").is_empty());
    // A group and a name narrow together.
    let a = index.narrowed(Some(1), &folder.fold("ad"));
    assert_eq!(a.len(), 3);
}

fn invalid(result: Result<(), IrError>) -> String {
    match result {
        Err(IrError::InvalidConfig(m)) => m,
        other => panic!("expected InvalidConfig, got {other:?}"),
    }
}

#[test]
fn a_declaration_the_project_cannot_hold_is_refused() {
    let registers = [register()];
    indexes::validate(&[index("de")], &registers).unwrap();
    type Breaks = Box<dyn Fn(&mut Index)>;
    let cases: Vec<(Breaks, &str)> = vec![
        (Box::new(|i| i.id = "Bad".into()), "[a-z0-9-]+"),
        (Box::new(|i| i.name = " ".into()), "blank"),
        (Box::new(|i| i.slug = "-x".into()), "no slug"),
        (Box::new(|i| i.register = "nope.xml".into()), "not a declared register"),
        (Box::new(|i| i.label.parts.clear()), "no part"),
        (
            Box::new(|i| i.label.parts = vec![LabelPart::Child("persName//x".into())]),
            "malformed",
        ),
        (Box::new(|i| i.collation = "not a locale!".into()), "no locale"),
        (Box::new(|i| i.page_size = 0), "page size"),
    ];
    for (change, fragment) in cases {
        let mut bad = index("de");
        change(&mut bad);
        let m = invalid(indexes::validate(&[bad], &registers));
        assert!(m.contains(fragment), "{fragment}: {m}");
    }
    let mut twice = index("de");
    twice.id = "other".into();
    let m = invalid(indexes::validate(&[index("de"), twice], &registers));
    assert!(m.contains("used twice"), "{m}");
}

#[test]
fn the_declaration_round_trips_as_stored() {
    let json = serde_json::to_string(&[index("de")]).unwrap();
    assert!(json.contains(r#""entity":{"element":"person"}"#), "{json}");
    let back: Vec<Index> = serde_json::from_str(&json).unwrap();
    assert_eq!(back, [index("de")]);
    let unknown = json.replace(r#""initials":true"#, r#""initials":true,"colour":"red""#);
    assert!(serde_json::from_str::<Vec<Index>>(&unknown).is_err());
}

#[test]
fn an_index_entity_refuses_an_ancestor_attribute() {
    let json = serde_json::to_string(&[index("de")]).unwrap();
    let with = json.replace(
        r#""entity":{"element":"person""#,
        r#""entity":{"element":"person","ancestor":"div","ancestor_attr":{"name":"type"}"#,
    );
    assert_ne!(with, json);
    assert!(serde_json::from_str::<Vec<Index>>(&with).is_err());
}

#[test]
fn indexes_round_trip_through_the_document_and_one_naming_no_register_is_refused() {
    use datei_store_build::ir::config_doc;
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(FILE).unwrap(),
            FILE,
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, PERSONS, &ConflictMap::default()).expect("load");
    db.ensure_view("Personen").expect("view");
    let mut doc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
        .expect("export");
    doc.project.registers = vec![Register { view: doc.views[0].name.clone(), ..register() }];
    doc.project.indexes = vec![index("de")];
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, "demo", &doc))
        .expect("apply");
    let stored = db.with_lifecycle_tx(|tx| indexes::read(tx.conn())).expect("read");
    assert_eq!(stored, [index("de")]);
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
        .expect("export");
    assert_eq!(exported.project.indexes, [index("de")]);

    let mut bad = exported.clone();
    bad.project.indexes[0].register = "gone.xml".into();
    let m = match config_doc::validate_definitions(&bad) {
        Err(IrError::InvalidConfig(m)) => m,
        other => panic!("{other:?}"),
    };
    assert!(m.contains("not a declared register"), "{m}");
}

const LETTER_1: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><profileDesc><particDesc><listPerson>
  <person xml:id="HETTNER"><persName>Hettner</persName></person>
</listPerson></particDesc></profileDesc></teiHeader><text><body><p>
  <persName ref="#HETTNER">H.</persName> und <persName ref="#ZOLA #HETTNER">beide</persName>
</p></body></text></TEI>"##;

const LETTER_2: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p>
  <persName ref="#HETTNER">Hettner</persName>
</p></body></text></TEI>"##;

/// Letters 2 and 1 (in that display order) in one view, letter 1 alone in
/// a second; the persons register with its copies in `particDesc`.
fn letters() -> (TempDir, IrDb, Vec<(String, datei_store_build::ir::ViewId)>) {
    use datei_store_build::ir::registers::CopyKind;
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let mut load = |path: &str, tei: &str| {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
        sf
    };
    let persons = load(FILE, PERSONS);
    let one = load("letters/1.xml", LETTER_1);
    let two = load("letters/2.xml", LETTER_2);
    let mut views = Vec::new();
    for (label, files) in [("Briefe", vec![two, one]), ("Auswahl", vec![one])] {
        let view = db.ensure_view(label).expect("view");
        for (i, sf) in files.into_iter().enumerate() {
            db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        }
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        let slug = db
            .with_lifecycle_tx(|tx| {
                Ok(datei_store_build::ir::db::list_views_with_slug_and_label_in_conn(tx.conn())?
                    .into_iter()
                    .find(|(id, _, _)| *id == view)
                    .map(|(_, slug, _)| slug)
                    .unwrap())
            })
            .expect("slug");
        views.push((slug, view));
    }
    let personen = db.ensure_view("Personen").expect("view");
    db.bind_view_file(personen, persons, ViewFileKind::Tei, 0).expect("bind");
    let register = Register {
        view: "personen".into(),
        copies: vec![CopyKind { element: "person".into(), within: Some("particDesc".into()) }],
        ..register()
    };
    db.with_lifecycle_tx(|tx| datei_store_build::ir::registers::write(tx.conn(), &[register]))
        .expect("write");
    db.rebuild_after_pointer_config_change().expect("resolve");
    (dir, db, views)
}

#[test]
fn occurrences_are_placed_by_view_then_unit_then_document_order() {
    use datei_store_build::ir::registers::{occurrences_of, Registers};
    let (_dir, mut db, views) = letters();
    let placed = db
        .with_lifecycle_tx(|tx| {
            let entity = |id: &str| -> datei_store_build::ir::NodeId {
                datei_store_build::ir::NodeId(
                    tx.conn()
                        .query_row(
                            "SELECT n.id FROM nodes n JOIN source_files f ON f.id = n.source_file_id \
                             WHERE f.original_path = ?1 AND n.xml_id = ?2",
                            rusqlite::params![FILE, id],
                            |r| r.get(0),
                        )
                        .unwrap(),
                )
            };
            let (hettner, zola, adler) = (entity("HETTNER"), entity("ZOLA"), entity("adler"));
            let registers = Registers::load(tx.conn())?;
            let found = occurrences_of(tx.conn(), &registers, &[hettner, zola, adler])?;
            // `#ZOLA #HETTNER` counts for both; the particDesc copy stands
            // for HETTNER; a person mentioned nowhere has none.
            assert_eq!(found[&hettner].len(), 3);
            assert_eq!(found[&zola].len(), 1);
            assert!(!found.contains_key(&adler));
            let placed = indexes::place(tx.conn(), &found, &indexes::place_views(tx.conn(), &views)?)?;
            Ok((placed[&hettner].clone(), placed[&zola].clone()))
        })
        .expect("placed");
    let (hettner, zola) = placed;
    let at: Vec<(&str, &str)> = hettner.iter().map(|p| (p.view.as_str(), p.unit_label.as_str())).collect();
    // Briefe shows letter 2 first; letter 1's two mentions follow in
    // document order; then the second view.
    let (briefe, auswahl) = (views[0].0.as_str(), views[1].0.as_str());
    assert_eq!(
        at,
        [
            (briefe, "Chunk 1"),
            (briefe, "Chunk 2"),
            (briefe, "Chunk 2"),
            (auswahl, "Chunk 1"),
            (auswahl, "Chunk 1")
        ]
    );
    assert_ne!(hettner[1].durable_id, hettner[2].durable_id);
    assert_eq!(zola.len(), 2);

    // A view not given (unpublished) is left out.
    let only_auswahl = db
        .with_lifecycle_tx(|tx| {
            let registers = Registers::load(tx.conn())?;
            let entity = datei_store_build::ir::NodeId(tx.conn().query_row(
                "SELECT id FROM nodes WHERE xml_id = 'ZOLA'",
                [],
                |r| r.get(0),
            )?);
            let found = occurrences_of(tx.conn(), &registers, &[entity])?;
            let placed = indexes::place(tx.conn(), &found, &indexes::place_views(tx.conn(), &views[1..])?)?;
            Ok(placed[&entity].iter().map(|p| p.view.clone()).collect::<Vec<_>>())
        })
        .expect("placed");
    assert_eq!(only_auswahl, [views[1].0.clone()]);
}
