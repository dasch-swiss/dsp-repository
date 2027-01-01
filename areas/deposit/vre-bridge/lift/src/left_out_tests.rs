use std::path::Path;

use oxigraph::model::Literal;

use crate::guard_tests::{MEMBERS_ONLY, PUBLIC, RESTRICTED, file, lift, output, page, refusal, text};
use crate::model::{self, KB, kb, nn};
use crate::snapshot::link_tests::{line, link};
use crate::snapshot::tests::{Fixture, boolean, integer, onto, plain};
use crate::snapshot::violations::Rule;
use crate::snapshot::vocab;
use crate::{LeftOut, LiftError};

const LEFT_OUT_DUMP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/pinned/left-out/dump");

#[test]
fn nothing_of_a_left_out_item_is_in_the_snapshot() {
    let fixture = left_out_fixture::left_out();
    let lifted = crate::lift(Path::new(LEFT_OUT_DUMP)).unwrap_or_else(|e| panic!("the fixture must lift: {e}"));
    let mut bytes = Vec::new();
    lifted.snapshot.write_to(&mut bytes).unwrap();
    let out = String::from_utf8(bytes).unwrap();
    let files = format!("{:?}", lifted.files);

    let leaked: Vec<&String> = fixture
        .traces
        .iter()
        .filter(|trace| out.contains(*trace) || files.contains(*trace))
        .collect();

    assert!(leaked.is_empty(), "{leaked:#?}\n{out}");
    assert_eq!(
        (lifted.left_out.resources, lifted.left_out.values),
        (fixture.resources, fixture.values)
    );
}

#[test]
fn the_fixture_leaves_out_an_item_of_every_class() {
    let classes = left_out_fixture::left_out().classes;

    let values = crate::snapshot::ValueKind::CLASSES.iter().map(|(class, _)| (*class).to_owned());
    let others = [
        "LinkValue",
        "Region",
        "LinkObj",
        "StillImageFileValue",
        "AudioFileValue",
        "MovingImageFileValue",
        "DocumentFileValue",
        "ArchiveFileValue",
        "TextFileValue",
        "StillImageExternalFileValue",
    ];
    let others = others.iter().map(|class| format!("{KB}{class}"));
    let missing: Vec<String> = values.chain(others).filter(|class| !classes.contains(class)).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

const BOOK: &str = "http://rdfh.ch/0803/BOOK";
const OTHER_BOOK: &str = "http://rdfh.ch/0803/OTHERBOOK";
const PAGE: &str = "http://rdfh.ch/0803/PAGE";
const OTHER_PAGE: &str = "http://rdfh.ch/0803/OTHERPAGE";
const REGION: &str = "http://rdfh.ch/0803/REGION";

fn project() -> Fixture {
    let mut f = Fixture::new();
    for (p, sup) in [
        ("isPartOfBook", kb::IS_PART_OF),
        ("hasSeqnum", kb::SEQNUM),
        ("hasBandTypeL", kb::HAS_LINK_TO),
    ] {
        f.onto_triple(&onto(p), model::RDFS_SUBPROPERTYOF, nn(sup));
    }
    page(&mut f, PAGE, Some(PUBLIC));
    f
}

fn connect(f: &mut Fixture, s: &str, p: &str, o: &str, permissions: &str) {
    let id = format!("LV{}", f.quads.len());
    let link_value = link(f, s, p, o, &id);
    f.add(&link_value, kb::HAS_PERMISSIONS, plain(permissions));
}

fn annotation(f: &mut Fixture, iri: &str, class: &str) {
    f.add(iri, model::RDF_TYPE, nn(class));
    f.add(iri, model::RDFS_LABEL, plain("annotation"));
    f.add(iri, kb::HAS_PERMISSIONS, plain(PUBLIC));
}

fn value(f: &mut Fixture, resource: &str, p: &str, class: &str, (source, o): (&str, Literal), permissions: &str) {
    let id = format!("V{}", f.quads.len());
    let v = format!("{resource}/values/{id}");
    f.add(resource, p, nn(&v));
    f.add(&v, model::RDF_TYPE, nn(class));
    f.add(&v, kb::VALUE_HAS_UUID, plain(&id));
    f.add(&v, source, o);
    f.add(&v, kb::HAS_PERMISSIONS, plain(permissions));
}

fn geometry(f: &mut Fixture, resource: &str, permissions: &str) {
    let source = (kb::VALUE_HAS_GEOMETRY, plain("{}"));
    value(f, resource, kb::HAS_GEOMETRY, kb::GEOM_VALUE, source, permissions);
}

fn delete(f: &mut Fixture, iri: &str) {
    f.add(iri, kb::IS_DELETED, boolean("true"));
}

fn left_out(f: &Fixture) -> (usize, usize) {
    let LeftOut { resources, values } = lift(f).unwrap_or_else(|e| panic!("must lift: {e}")).left_out;
    (resources, values)
}

fn closed_world(f: &Fixture) -> Vec<Rule> {
    match lift(f) {
        Err(LiftError::ClosedWorld(report)) => report.iter().map(|(rule, _, _)| *rule).collect(),
        Err(other) => panic!("not a closed-world refusal: {other}"),
        Ok(_) => panic!("the fixture must be refused"),
    }
}

#[test]
fn a_link_or_membership_to_a_left_out_resource_is_dropped() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
    page(&mut f, BOOK, Some(PUBLIC));
    connect(&mut f, PAGE, &onto("hasBandTypeL"), OTHER_PAGE, PUBLIC);
    connect(&mut f, PAGE, &onto("hasBandTypeL"), BOOK, PUBLIC);
    connect(&mut f, PAGE, &onto("isPartOfBook"), OTHER_PAGE, PUBLIC);
    connect(&mut f, PAGE, &onto("isPartOfBook"), BOOK, PUBLIC);

    let out = output(&f);

    assert!(!out.contains(OTHER_PAGE), "{out}");
    assert!(out.contains(&line(PAGE, &onto("hasBandTypeL"), BOOK)), "{out}");
    assert!(out.contains(&line(PAGE, vocab::DAO_IS_PART_OF, BOOK)), "{out}");
    assert_eq!(left_out(&f), (1, 0));
}

#[test]
fn a_link_whose_link_value_is_left_out_is_dropped() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(PUBLIC));
    connect(&mut f, PAGE, &onto("hasBandTypeL"), OTHER_PAGE, MEMBERS_ONLY);

    let out = output(&f);

    assert!(!out.contains("hasBandTypeL") && out.contains(OTHER_PAGE), "{out}");
    assert_eq!(left_out(&f), (0, 1));
}

#[test]
fn a_link_another_public_link_value_describes_stays() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(PUBLIC));
    connect(&mut f, PAGE, &onto("hasBandTypeL"), OTHER_PAGE, MEMBERS_ONLY);
    connect(&mut f, PAGE, &onto("hasBandTypeL"), OTHER_PAGE, PUBLIC);

    assert!(output(&f).contains(&line(PAGE, &onto("hasBandTypeL"), OTHER_PAGE)));
}

#[test]
fn a_part_that_loses_its_only_whole_is_left_out_with_what_hangs_on_it() {
    let mut f = project();
    page(&mut f, BOOK, Some(MEMBERS_ONLY));
    page(&mut f, OTHER_PAGE, Some(PUBLIC));
    text(&mut f, OTHER_PAGE, "PARTTEXT", Some(PUBLIC));
    text(&mut f, OTHER_PAGE, "PARTSECRET", Some(MEMBERS_ONLY));
    connect(&mut f, OTHER_PAGE, &onto("isPartOfBook"), BOOK, PUBLIC);
    annotation(&mut f, REGION, kb::REGION);
    connect(&mut f, REGION, kb::IS_REGION_OF, OTHER_PAGE, PUBLIC);

    let out = output(&f);

    for gone in [BOOK, OTHER_PAGE, REGION, "PARTTEXT"] {
        assert!(!out.contains(gone), "{gone}\n{out}");
    }
    assert_eq!(left_out(&f), (3, 0));
}

#[test]
fn a_part_whose_only_membership_link_value_is_left_out_is_left_out() {
    let mut f = project();
    page(&mut f, BOOK, Some(PUBLIC));
    page(&mut f, OTHER_PAGE, Some(PUBLIC));
    connect(&mut f, OTHER_PAGE, &onto("isPartOfBook"), BOOK, MEMBERS_ONLY);

    let out = output(&f);

    assert!(!out.contains(OTHER_PAGE) && out.contains(BOOK), "{out}");
    assert_eq!(left_out(&f), (1, 0));
}

#[test]
fn a_part_with_another_whole_left_stays_with_that_one() {
    let mut f = project();
    page(&mut f, BOOK, Some(MEMBERS_ONLY));
    page(&mut f, OTHER_BOOK, Some(PUBLIC));
    connect(&mut f, PAGE, &onto("isPartOfBook"), BOOK, PUBLIC);
    connect(&mut f, PAGE, &onto("isPartOfBook"), OTHER_BOOK, PUBLIC);

    let out = output(&f);

    assert!(out.contains(&line(PAGE, vocab::DAO_IS_PART_OF, OTHER_BOOK)), "{out}");
    assert_eq!(left_out(&f), (1, 0));
}

#[test]
fn a_part_of_a_deleted_whole_alone_stays() {
    let mut f = project();
    page(&mut f, BOOK, Some(PUBLIC));
    delete(&mut f, BOOK);
    connect(&mut f, PAGE, &onto("isPartOfBook"), BOOK, PUBLIC);
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));

    assert!(output(&f).contains(PAGE));
    assert_eq!(left_out(&f), (1, 0));
}

#[test]
fn an_annotation_that_loses_its_last_target_is_left_out_also_when_the_others_are_deleted() {
    for (class, property) in [(kb::REGION, kb::IS_REGION_OF), (kb::LINK_OBJ, kb::HAS_LINK_TO)] {
        let mut f = project();
        page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
        page(&mut f, BOOK, Some(PUBLIC));
        delete(&mut f, BOOK);
        annotation(&mut f, REGION, class);
        connect(&mut f, REGION, property, OTHER_PAGE, PUBLIC);
        connect(&mut f, REGION, property, BOOK, PUBLIC);

        assert!(!output(&f).contains(REGION), "{class}");
        assert_eq!(left_out(&f), (2, 0), "{class}");
    }
}

#[test]
fn an_annotation_with_another_target_left_stays_with_that_one() {
    for (class, property) in [(kb::REGION, kb::IS_REGION_OF), (kb::LINK_OBJ, kb::HAS_LINK_TO)] {
        let mut f = project();
        page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
        annotation(&mut f, REGION, class);
        connect(&mut f, REGION, property, OTHER_PAGE, PUBLIC);
        connect(&mut f, REGION, property, PAGE, PUBLIC);

        let out = output(&f);

        assert!(out.contains(&line(REGION, vocab::OA_HAS_TARGET, PAGE)), "{out}");
        assert!(!out.contains(OTHER_PAGE), "{out}");
    }
}

#[test]
fn an_annotation_without_a_target_none_of_them_left_out_refuses() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
    page(&mut f, BOOK, Some(PUBLIC));
    delete(&mut f, BOOK);
    annotation(&mut f, REGION, kb::REGION);
    connect(&mut f, REGION, kb::IS_REGION_OF, BOOK, PUBLIC);

    assert_eq!(closed_world(&f), [Rule::MissingAnnotationTarget]);
}

#[test]
fn a_region_that_loses_its_only_geometry_is_left_out() {
    let mut f = project();
    annotation(&mut f, REGION, kb::REGION);
    connect(&mut f, REGION, kb::IS_REGION_OF, PAGE, PUBLIC);
    geometry(&mut f, REGION, MEMBERS_ONLY);

    assert!(!output(&f).contains(REGION));
    assert_eq!(left_out(&f), (1, 0));

    geometry(&mut f, REGION, PUBLIC);

    assert!(output(&f).contains(REGION));
    assert_eq!(left_out(&f), (0, 1));
}

#[test]
fn a_region_whose_comment_and_colour_are_left_out_stays_as_highlighting() {
    let mut f = project();
    annotation(&mut f, REGION, kb::REGION);
    connect(&mut f, REGION, kb::IS_REGION_OF, PAGE, PUBLIC);
    geometry(&mut f, REGION, PUBLIC);
    let comment = (kb::VALUE_HAS_STRING, plain("secret comment"));
    value(&mut f, REGION, kb::HAS_COMMENT, kb::TEXT_VALUE, comment, MEMBERS_ONLY);
    let colour = (kb::VALUE_HAS_COLOR, plain("#c0ffee"));
    value(&mut f, REGION, kb::HAS_COLOR, kb::COLOR_VALUE, colour, MEMBERS_ONLY);

    let out = output(&f);

    assert!(
        out.contains(&line(REGION, vocab::OA_MOTIVATED_BY, vocab::OA_HIGHLIGHTING)),
        "{out}"
    );
    assert!(!out.contains("secret comment") && !out.contains("c0ffee"), "{out}");
    assert_eq!(left_out(&f), (0, 2));
}

#[test]
fn a_resource_whose_file_value_is_left_out_stays_without_representation_or_selected_file() {
    let mut f = project();
    file(&mut f, PAGE, "IMAGE", kb::STILL_IMAGE_FILE_VALUE, MEMBERS_ONLY);

    let out = output(&f);

    assert!(out.contains(PAGE) && !out.contains("epresentation"), "{out}");
    assert_eq!(lift(&f).unwrap().files.of(PAGE), Some([].as_slice()));
    assert_eq!(left_out(&f), (0, 1));
}

#[test]
fn a_left_out_resource_has_no_selected_files() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
    file(&mut f, OTHER_PAGE, "IMAGE", kb::STILL_IMAGE_FILE_VALUE, PUBLIC);

    assert_eq!(lift(&f).unwrap().files.of(OTHER_PAGE), None);
}

#[test]
fn a_resource_whose_seqnum_is_left_out_stays_without_one() {
    let mut f = project();
    let seqnum = (kb::VALUE_HAS_INTEGER, integer("7"));
    value(&mut f, PAGE, &onto("hasSeqnum"), kb::INT_VALUE, seqnum, MEMBERS_ONLY);

    let out = output(&f);

    assert!(out.contains(PAGE) && !out.contains(vocab::DAO_SEQNUM), "{out}");
    assert_eq!(left_out(&f), (0, 1));
}

#[test]
fn a_uri_value_to_a_left_out_item_is_dropped_and_not_counted() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
    for uri in [
        OTHER_PAGE,
        "https://ark.dasch.swiss/ark:/72163/1/0803/OTHERPAGEx",
        "https://example.org/shown",
    ] {
        let uri = (kb::VALUE_HAS_URI, Literal::new_typed_literal(uri, nn(model::XSD_ANYURI)));
        value(&mut f, PAGE, &onto("hasUrl"), kb::URI_VALUE, uri, PUBLIC);
    }

    let out = output(&f);

    assert!(!out.contains("OTHERPAGE") && out.contains("https://example.org/shown"), "{out}");
    assert_eq!(out.lines().filter(|l| l.contains(&onto("hasUrl"))).count(), 2, "{out}");
    assert_eq!(left_out(&f), (1, 0));
}

#[test]
fn a_link_in_formatted_text_goes_and_an_id_in_running_text_stays() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
    let named = |what: &str| format!("{what} {OTHER_PAGE} end");
    f.resource(BOOK, "Book", &named("label"));
    f.add(BOOK, kb::HAS_PERMISSIONS, plain(PUBLIC));
    let image = file(&mut f, BOOK, "IMAGE", kb::STILL_IMAGE_FILE_VALUE, PUBLIC);
    f.add(&image, kb::HAS_AUTHORSHIP, plain(&named("author")));
    f.add(&image, kb::HAS_COPYRIGHT_HOLDER, plain(OTHER_PAGE));
    let formatted = text(&mut f, PAGE, "TEXT", Some(PUBLIC));
    let xml = |link: &str| format!("<t>{link}, {}<!-- {OTHER_PAGE} --></t>", named("text"));
    f.add(
        &formatted,
        kb::VALUE_HAS_XML,
        plain(&xml(&format!("<a href='{OTHER_PAGE}'>the page</a>"))),
    );

    let out = output(&f);

    for kept in [&named("label"), &named("author"), OTHER_PAGE, &xml("the page")] {
        assert!(out.contains(&format!("\"{kept}\"")), "{kept}\n{out}");
    }
    assert!(!out.contains("href"), "{out}");
}

#[test]
fn a_left_out_subject_is_not_checked_against_the_closed_list() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
    f.add(OTHER_PAGE, "http://purl.org/dc/terms/title", plain("x"));
    let hidden = text(&mut f, PAGE, "HIDDEN", Some(MEMBERS_ONLY));
    f.add(&hidden, "http://purl.org/dc/terms/title", plain("x"));

    assert_eq!(left_out(&f), (1, 1));
}

#[test]
fn unreadable_permissions_refuse_and_only_they_are_listed() {
    let mut f = project();
    page(&mut f, OTHER_PAGE, Some(MEMBERS_ONLY));
    text(&mut f, PAGE, "HIDDEN", Some(RESTRICTED));
    let missing = text(&mut f, OTHER_PAGE, "MISSING", None);
    let malformed = text(&mut f, PAGE, "MALFORMED", Some("X knora-admin:UnknownUser"));

    let subjects: Vec<String> = refusal(&f).into_iter().map(|v| v.subject).collect();

    assert_eq!(subjects, [missing, malformed]);
}

#[test]
fn a_project_with_nothing_public_gives_two_counts_and_names_no_item() {
    let mut f = Fixture::new();
    page(&mut f, BOOK, Some(MEMBERS_ONLY));
    page(&mut f, PAGE, Some(PUBLIC));
    f.onto_triple(&onto("isPartOfBook"), model::RDFS_SUBPROPERTYOF, nn(kb::IS_PART_OF));
    connect(&mut f, PAGE, &onto("isPartOfBook"), BOOK, PUBLIC);

    let err = lift(&f).expect_err("nothing is public");

    let two = LeftOut { resources: 2, values: 0 };
    assert!(matches!(err, LiftError::NothingPublic { left_out } if left_out == two), "{err}");
    assert!(!err.to_string().contains("rdfh.ch"), "{err}");
}

#[test]
fn a_project_without_any_resource_lifts() {
    let mut f = Fixture::new();
    let node = "http://rdfh.ch/lists/0803/ROOT";
    f.add(node, model::RDF_TYPE, nn(kb::LIST_NODE));
    f.add(node, kb::IS_ROOT_NODE, boolean("true"));

    assert!(output(&f).contains(node));
}

#[test]
fn a_public_project_is_written_as_if_nothing_had_been_filtered() {
    let mut f = project();
    page(&mut f, BOOK, Some(PUBLIC));
    connect(&mut f, PAGE, &onto("isPartOfBook"), BOOK, PUBLIC);
    text(&mut f, PAGE, "TEXT", Some(PUBLIC));

    assert_eq!(output(&f), crate::snapshot::tests::output(&f.dump()));
    assert_eq!(left_out(&f), (0, 0));
}
