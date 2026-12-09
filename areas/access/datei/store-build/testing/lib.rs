//! A small project for the Rebuild: two directories with a cross-file
//! pointer, an ODD with a parent ODD, a CSS file, a register of persons
//! with an index over it, a file-based view over the editions and the
//! register with a finder field, a file-driven view with a driving file,
//! a panel TOC, a landing TOC and an image map with a table. `testonly`:
//! the files go into `datei_ports_fake` through
//! `datei_core_testing::ProjectBuilder`.

use datei_core::files::{FileRole, LogicalPath, ProjectFiles};
use datei_core_testing::ProjectBuilder;
use datei_store_build::ir::config_doc::{ConfigDoc, CONFIG_FORMAT_VERSION};
use datei_store_build::ir::SCHEMA_VERSION;

pub mod support;

/// `a/one.xml` points at `b/two.xml#x`.
const ONE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>One</title></titleStmt><publicationStmt><p>P</p></publicationStmt><sourceDesc><p>S</p></sourceDesc></fileDesc></teiHeader><text><body><p>Hello <ref target="../b/two.xml#x">there</ref></p></body></text></TEI>"#;

/// `b/two.xml` names the person `p1` of `registers/persons.xml`.
const TWO: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>Two</title></titleStmt><publicationStmt><p>P</p></publicationStmt><sourceDesc><p>S</p></sourceDesc></fileDesc></teiHeader><text><body><p xml:id="x">World <persName ref="../registers/persons.xml#p1">Ada</persName></p></body></text></TEI>"#;

const PERSONS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>Persons</title></titleStmt><publicationStmt><p>P</p></publicationStmt><sourceDesc><p>S</p></sourceDesc></fileDesc></teiHeader><text><body><listPerson><person xml:id="p1"><persName>Ada</persName></person><person xml:id="p2"><persName>Bob</persName></person></listPerson></body></text></TEI>"#;

const PARENT_ODD: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><schemaSpec ident="parent"><elementSpec ident="p" mode="change"><model behaviour="paragraph"/></elementSpec></schemaSpec></body></text></TEI>"#;

const CHILD_ODD: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><schemaSpec ident="child" source="parent.odd"><elementSpec ident="ref" mode="change"><model behaviour="inline"/></elementSpec></schemaSpec></body></text></TEI>"#;

const CSS: &str = "p { margin: 0; }\n";

const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>D</title></titleStmt><sourceDesc><listWit><witness xml:id="w1"><abbr>W1</abbr></witness><witness xml:id="w2"><abbr>W2</abbr></witness></listWit></sourceDesc></fileDesc></teiHeader><text><body><p>n/a</p></body></text><standOff><linkGrp type="alignment" xml:id="W.1" n="One" domains="#w1 #w2"><link xml:id="W.1.1" target="a/one.xml#x b/two.xml#x"/></linkGrp></standOff></TEI>"##;

pub const TOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item><list><head>Books</head><item corresp="driven#W.1"/></list></item></list></standOff></TEI>"##;

/// The landing TOC: a link to each view.
pub const LANDING_TOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff><list type="toc"><item corresp="main">Main</item><item corresp="driven#W.1">Driven</item></list></standOff></TEI>"##;

/// The image map: each paragraph's `xml:id` is looked up in its table.
pub const IMAGE_MAP: &str = r#"[[source]]
name = "pages"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/iiif/3/{value}"
table = "images/pages.csv"

[[rule]]
name = "paragraphs"
selector = "tei-p"
key = [{ xml_id = true }]
source = "pages"
role = "facsimile"
"#;

/// The image map's table.
pub const IMAGE_TABLE: &str = "key,value,label\nx,img-x,Paragraph x\n";

/// Every file of the project: layout path, role, content. Directories
/// `a/`, `b/` and `registers/` hold the editions, and `odd/child.odd` includes its
/// parent `odd/parent.odd` through `schemaSpec/@source`, relative to
/// the including ODD.
const FILES: [(&str, FileRole, &str); 11] = [
    ("a/one.xml", FileRole::Edition, ONE),
    ("b/two.xml", FileRole::Edition, TWO),
    ("registers/persons.xml", FileRole::Edition, PERSONS),
    ("odd/child.odd", FileRole::Odd, CHILD_ODD),
    ("odd/parent.odd", FileRole::Odd, PARENT_ODD),
    ("style.css", FileRole::Css, CSS),
    ("driving.xml", FileRole::DrivingFile, DRIVING),
    ("toc.xml", FileRole::Toc, TOC),
    ("contents.xml", FileRole::Toc, LANDING_TOC),
    ("images/map.toml", FileRole::ImageMap, IMAGE_MAP),
    ("images/pages.csv", FileRole::ImageTable, IMAGE_TABLE),
];

/// The configuration document of the project. `main` is file-based over
/// both editions and the register, one chunk per file, with the sortable
/// finder field `title`;
/// `driven` is file-driven over `driving.xml`; the panel TOC `books` is
/// `toc.xml` and the landing TOC `contents` is `contents.xml`; the image
/// map `images` is `images/map.toml`; the index `persons` lists the
/// register's persons.
pub fn config_toml() -> String {
    format!(
        r#"
[meta]
schema_version = {SCHEMA_VERSION}
config_format_version = {CONFIG_FORMAT_VERSION}
project_id = "rebuild-fixture"

[project]
publisher_levels = true
view_filter_label = "Korpus"

[project.pointer_config]
mode = "positive_list"
attributes = ["target", "ref", "from", "to"]

[project.whitespace_config]
honour_xml_space = true

[project.theme.tokens]
primary = "rgb(122, 59, 46)"

[[project.registers]]
file = "registers/persons.xml"
view = "main"

[[project.indexes]]
id = "persons"
name = "Persons"
slug = "persons"
register = "registers/persons.xml"
entity = {{ element = "person" }}
label = {{ parts = [{{ child = "persName" }}] }}
collation = "und"
page_size = 25
initials = true

[[project.tocs]]
name = "books"
role = "panel"
path = "toc.xml"

[[project.tocs]]
name = "contents"
role = "landing"
path = "contents.xml"

[[project.image_maps]]
name = "images"
path = "images/map.toml"

[[views]]
name = "main"
label = "Main"

[[views.config]]
key = "view.chunking"
value = "split"

[[views.config]]
key = "finder.label"
value = "Find"

[[views.config]]
key = "finder.page_size"
value = "10"

[[views.config]]
key = "finder.fields"
value = '''[{{"id":"title","name":"Title","type":"text","element":"title","value":"text","collation":"und","filterable":false,"sortable":true,"shown":true}}]'''

[[views.files]]
original_path = "a/one.xml"
kind = "tei"
sort_index = 0

[[views.files]]
original_path = "b/two.xml"
kind = "tei"
sort_index = 1

[[views.files]]
original_path = "registers/persons.xml"
kind = "tei"
sort_index = 2

[[views]]
name = "driven"
label = "Driven"
driving_file = "driving.xml"

[[views.config]]
key = "view.display_unit_kind"
value = "file_driven"
"#
    )
}

/// The fixture's configuration, parsed.
pub fn config() -> ConfigDoc {
    ConfigDoc::parse(&config_toml()).expect("the fixture configuration parses")
}

/// The files of [`FILES`] that `keep` accepts, with the fixture's configuration, as a project
/// read through `ProjectFiles`.
pub fn project_files_where(keep: impl Fn(&str) -> bool) -> ProjectFiles {
    ProjectFiles::open(builder_where(keep).into_source()).expect("the fixture project opens")
}

/// The files of [`FILES`] that `keep` accepts, with the fixture's configuration, as a project a
/// test can still add files to.
pub fn builder_where(keep: impl Fn(&str) -> bool) -> ProjectBuilder {
    let mut project = ProjectBuilder::new();
    for (path, role, text) in FILES.iter().filter(|(path, _, _)| keep(path)) {
        project
            .insert(LogicalPath::new(path).expect("a logical path"), *role, text.as_bytes().to_vec())
            .expect("a layout entry");
    }
    project.configuration(config_toml());
    project
}

/// The logical path of every file of the fixture.
pub fn logical_paths() -> Vec<LogicalPath> {
    FILES
        .iter()
        .map(|(path, _, _)| LogicalPath::new(path).expect("a logical path"))
        .collect()
}

/// The fixture: every file, and its configuration.
pub fn fixture() -> (ProjectFiles, ConfigDoc) {
    (project_files_where(|_| true), config())
}
