//! The file layout: every file of one edition, by logical path, role and,
//! when known, SHA-256, and its TEI document `file-layout.xml`.

use std::collections::BTreeMap;
use std::fmt;

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use roxmltree::{Document, Node};
use sha2::{Digest, Sha256};

use super::{LayoutError, LogicalPath};

const TEI_NS: &str = "http://www.tei-c.org/ns/1.0";

/// The bytes `@target` percent-encodes in each path segment, besides every
/// non-ASCII byte. `/` stays the segment separator.
const TARGET_SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'#')
    .add(b'%')
    .add(b'?')
    .add(b'"')
    .add(b'<')
    .add(b'>')
    .add(b'&')
    .add(b':')
    .add(b'\\')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'|')
    .add(b'^');

/// A SHA-256 digest of a file's bytes, written as 64 lower-hex characters.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentHash([u8; 32]);

/// A string [`ContentHash::parse`] refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HashError {
    #[error("expected 64 hex characters, found {len}")]
    WrongLength { len: usize },
    #[error("expected lower-case hex digits only")]
    NotLowerHex,
}

impl ContentHash {
    /// The SHA-256 of `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// Reads 64 lower-hex characters. Upper case and any other length are
    /// refused.
    pub fn parse(s: &str) -> Result<Self, HashError> {
        if s.len() != 64 {
            return Err(HashError::WrongLength { len: s.len() });
        }
        let mut out = [0u8; 32];
        for (byte, [hi, lo]) in out.iter_mut().zip(s.as_bytes().as_chunks::<2>().0) {
            *byte = (lower_hex_digit(*hi)? << 4) | lower_hex_digit(*lo)?;
        }
        Ok(Self(out))
    }
}

fn lower_hex_digit(b: u8) -> Result<u8, HashError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err(HashError::NotLowerHex),
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({self})")
    }
}

/// What a file is to the edition. A file has exactly one role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileRole {
    Edition,
    Odd,
    Css,
    DrivingFile,
    Toc,
    /// An image map (`ir::image_map`).
    ImageMap,
    /// A CSV table an image map's source names (`ir::image_table`).
    ImageTable,
}

impl FileRole {
    /// Every role, in the order the layout's counts are printed.
    pub const ALL: [FileRole; 7] = [
        FileRole::Edition,
        FileRole::Odd,
        FileRole::Css,
        FileRole::DrivingFile,
        FileRole::Toc,
        FileRole::ImageMap,
        FileRole::ImageTable,
    ];

    /// The role's name in `bibl/@type`.
    pub fn as_str(self) -> &'static str {
        match self {
            FileRole::Edition => "edition",
            FileRole::Odd => "odd",
            FileRole::Css => "css",
            FileRole::DrivingFile => "driving-file",
            FileRole::Toc => "toc",
            FileRole::ImageMap => "image-map",
            FileRole::ImageTable => "image-table",
        }
    }

    /// The role named `name` in `bibl/@type`.
    pub fn from_name(name: &str) -> Option<FileRole> {
        FileRole::ALL.into_iter().find(|role| role.as_str() == name)
    }

    /// The role of a source file of `category` (`source_files.category`):
    /// `tei` is an edition file, `odd` an ODD, `css` a CSS file.
    pub fn from_category(category: &str) -> Option<FileRole> {
        match category {
            "tei" => Some(FileRole::Edition),
            "odd" => Some(FileRole::Odd),
            "css" => Some(FileRole::Css),
            _ => None,
        }
    }
}

impl fmt::Display for FileRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One file of the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutEntry {
    pub path: LogicalPath,
    pub role: FileRole,
    /// The SHA-256 the layout records, when it records one. It is
    /// advisory: [`super::ProjectFiles::read`] warns when the bytes differ.
    pub hash: Option<ContentHash>,
}

/// Every file of one edition, sorted by logical path. No two paths are
/// equal, nor equal ignoring ASCII case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileLayout {
    entries: BTreeMap<LogicalPath, LayoutEntry>,
}

impl FileLayout {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `entry`. A path already listed, or one equal to a listed path
    /// ignoring ASCII case, is refused.
    pub fn insert(&mut self, entry: LayoutEntry) -> Result<(), LayoutError> {
        if let Some(existing) = self.collides(&entry.path) {
            return Err(if existing.path == entry.path {
                LayoutError::DuplicatePath { path: entry.path.to_string() }
            } else {
                LayoutError::CaseCollision {
                    path: entry.path.to_string(),
                    existing: existing.path.to_string(),
                }
            });
        }
        self.entries.insert(entry.path.clone(), entry);
        Ok(())
    }

    /// The entry at `path`, or at a path equal to it ignoring ASCII case.
    pub fn collides(&self, path: &LogicalPath) -> Option<&LayoutEntry> {
        self.by_path(path)
            .or_else(|| self.all().find(|e| e.path.eq_ignore_ascii_case(path)))
    }

    /// The entries of `role`, in path order.
    pub fn entries(&self, role: FileRole) -> impl Iterator<Item = &LayoutEntry> + '_ {
        self.entries.values().filter(move |e| e.role == role)
    }

    /// Every entry, in path order.
    pub fn all(&self) -> impl Iterator<Item = &LayoutEntry> + '_ {
        self.entries.values()
    }

    pub fn by_path(&self, path: &LogicalPath) -> Option<&LayoutEntry> {
        self.entries.get(path)
    }

    /// The layout as a TEI document. The same entries always give the same
    /// bytes.
    pub fn to_tei(&self) -> String {
        let mut out = String::from(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\">\n",
            "  <teiHeader>\n",
            "    <fileDesc>\n",
            "      <titleStmt><title>File layout</title></titleStmt>\n",
            "      <publicationStmt><p>Written by DaTEI.</p></publicationStmt>\n",
            "      <sourceDesc><p>The files of one edition, by logical path and SHA-256.</p></sourceDesc>\n",
            "    </fileDesc>\n",
            "  </teiHeader>\n",
            "  <text>\n",
            "    <body>\n",
            "      <listBibl type=\"file-layout\">\n",
        ));
        for entry in self.entries.values() {
            let idno = entry
                .hash
                .map(|hash| format!("<idno type=\"sha256\">{hash}</idno>"))
                .unwrap_or_default();
            out.push_str(&format!(
                "        <bibl type=\"{}\"><ptr target=\"{}\"/>{idno}</bibl>\n",
                entry.role.as_str(),
                encode_target(&entry.path),
            ));
        }
        out.push_str(concat!("      </listBibl>\n", "    </body>\n", "  </text>\n", "</TEI>\n",));
        out
    }

    /// Reads a layout written by [`FileLayout::to_tei`]. Each refusal names
    /// the entry.
    pub fn parse(xml: &str) -> Result<FileLayout, LayoutError> {
        let doc = Document::parse(xml).map_err(|e| LayoutError::IllFormed { reason: e.to_string() })?;
        let mut lists = doc
            .descendants()
            .filter(|n| is_tei(n, "listBibl") && n.attribute("type") == Some("file-layout"));
        let list = lists.next().ok_or(LayoutError::NoFileLayout)?;
        if lists.next().is_some() {
            return Err(LayoutError::SecondFileLayout);
        }

        let mut layout = FileLayout::new();
        for (i, bibl) in list.children().filter(|n| is_tei(n, "bibl")).enumerate() {
            layout.insert(parse_entry(bibl, i + 1)?)?;
        }
        Ok(layout)
    }
}

fn is_tei(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(TEI_NS)
}

fn parse_entry(bibl: Node, position: usize) -> Result<LayoutEntry, LayoutError> {
    let target = bibl
        .children()
        .find(|n| is_tei(n, "ptr"))
        .and_then(|ptr| ptr.attribute("target"));
    let entry = match target {
        Some(t) => t.to_string(),
        None => format!("#{position}"),
    };

    let bad = |reason: String| LayoutError::BadEntry { entry: entry.clone(), reason };

    let role = match bibl.attribute("type") {
        None => return Err(bad("no role (`bibl/@type`)".to_string())),
        Some(r) => FileRole::from_name(r).ok_or_else(|| bad(format!("unknown role `{r}`")))?,
    };

    let Some(target) = target else {
        return Err(bad("no `ptr/@target`".to_string()));
    };
    let path = decode_target(target, &entry)?;

    let hash = bibl
        .children()
        .find(|n| is_tei(n, "idno") && n.attribute("type") == Some("sha256"))
        .map(|idno| {
            let value = idno.text().unwrap_or("").trim();
            ContentHash::parse(value).map_err(|source| bad(format!("malformed sha256 `{value}`: {source}")))
        })
        .transpose()?;

    Ok(LayoutEntry { path, role, hash })
}

fn encode_target(path: &LogicalPath) -> String {
    path.as_str()
        .split('/')
        .map(|segment| utf8_percent_encode(segment, TARGET_SEGMENT).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

const MALFORMED_ESCAPE: &str = "a `%` not followed by two hex digits";
const ENCODED_SLASH: &str = "a segment decodes to one holding `/`";
const NOT_UTF8: &str = "does not decode to UTF-8";

fn decode_target(target: &str, entry: &str) -> Result<LogicalPath, LayoutError> {
    let bad = |reason: &str| LayoutError::BadPath { path: entry.to_string(), reason: reason.to_string() };
    let mut segments = Vec::new();
    for segment in target.split('/') {
        if !escapes_are_well_formed(segment) {
            return Err(bad(MALFORMED_ESCAPE));
        }
        let decoded = percent_decode_str(segment).decode_utf8().map_err(|_| bad(NOT_UTF8))?;
        if decoded.contains('/') {
            return Err(bad(ENCODED_SLASH));
        }
        segments.push(decoded);
    }
    LogicalPath::new(&segments.join("/")).map_err(|e| match LayoutError::from(e) {
        LayoutError::BadPath { reason, .. } => LayoutError::BadPath { path: entry.to_string(), reason },
        other => other,
    })
}

/// Whether every `%` in `segment` starts a `%XX` escape.
fn escapes_are_well_formed(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.iter().enumerate().all(|(i, &b)| {
        b != b'%'
            || (bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn entry(path: &str, role: FileRole, bytes: &[u8]) -> LayoutEntry {
        LayoutEntry {
            path: LogicalPath::new(path).unwrap(),
            role,
            hash: Some(ContentHash::of(bytes)),
        }
    }

    fn layout(entries: impl IntoIterator<Item = LayoutEntry>) -> FileLayout {
        let mut l = FileLayout::new();
        for e in entries {
            l.insert(e).unwrap();
        }
        l
    }

    fn sample() -> Vec<LayoutEntry> {
        vec![
            entry("1553.xml", FileRole::Edition, b"a"),
            entry("odd/tei.odd", FileRole::Odd, b"b"),
            entry("style.css", FileRole::Css, b"c"),
            entry("driving.xml", FileRole::DrivingFile, b"d"),
            entry("toc.xml", FileRole::Toc, b"e"),
            entry("Briefe/BNR2.xml", FileRole::Edition, b"f"),
            entry("images/map.toml", FileRole::ImageMap, b"g"),
            entry("images/pages.csv", FileRole::ImageTable, b"h"),
        ]
    }

    /// A layout document whose list holds `bibls` verbatim.
    fn doc(bibls: &str) -> String {
        format!(
            r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><listBibl type="file-layout">{bibls}</listBibl></body></text></TEI>"#
        )
    }

    fn bibl(role: &str, target: &str, hash: &str) -> String {
        format!(r#"<bibl type="{role}"><ptr target="{target}"/><idno type="sha256">{hash}</idno></bibl>"#)
    }

    fn parse_err(xml: &str) -> LayoutError {
        FileLayout::parse(xml).unwrap_err()
    }

    /// Asserts `xml` is refused as a bad entry named `entry`, whose reason
    /// holds `reason`.
    fn assert_bad_entry(xml: &str, entry: &str, reason: &str) {
        match parse_err(xml) {
            LayoutError::BadEntry { entry: e, reason: r } => {
                assert_eq!(e, entry);
                assert!(r.contains(reason), "{r:?} lacks {reason:?}");
            }
            other => panic!("expected BadEntry, got {other:?}"),
        }
    }

    /// Asserts `xml` is refused as a bad path named `entry`, whose reason
    /// holds `reason`.
    fn assert_bad_path(xml: &str, entry: &str, reason: &str) {
        match parse_err(xml) {
            LayoutError::BadPath { path, reason: r } => {
                assert_eq!(path, entry);
                assert!(r.contains(reason), "{r:?} lacks {reason:?}");
            }
            other => panic!("expected BadPath, got {other:?}"),
        }
    }

    #[test]
    fn content_hash_of_a_known_input_gives_the_known_hex() {
        assert_eq!(ContentHash::of(b"abc").to_string(), ABC_SHA256);
    }

    #[test]
    fn content_hash_parse_reads_its_display() {
        let h = ContentHash::of(b"abc");
        assert_eq!(ContentHash::parse(&h.to_string()), Ok(h));
    }

    #[test]
    fn content_hash_parse_refuses_upper_case() {
        assert_eq!(ContentHash::parse(&ABC_SHA256.to_uppercase()), Err(HashError::NotLowerHex));
    }

    #[test]
    fn content_hash_parse_refuses_a_wrong_length() {
        assert_eq!(ContentHash::parse(&ABC_SHA256[..62]), Err(HashError::WrongLength { len: 62 }));
        assert_eq!(
            ContentHash::parse(&format!("{ABC_SHA256}0")),
            Err(HashError::WrongLength { len: 65 })
        );
    }

    #[test]
    fn file_role_names_read_back() {
        for role in FileRole::ALL {
            assert_eq!(FileRole::from_name(role.as_str()), Some(role));
        }
        assert_eq!(FileRole::DrivingFile.as_str(), "driving-file");
        assert_eq!(FileRole::ImageMap.as_str(), "image-map");
        assert_eq!(FileRole::ImageTable.as_str(), "image-table");
        assert_eq!(FileRole::from_name("schema"), None);
    }

    #[test]
    fn source_file_categories_map_to_roles() {
        assert_eq!(FileRole::from_category("tei"), Some(FileRole::Edition));
        assert_eq!(FileRole::from_category("odd"), Some(FileRole::Odd));
        assert_eq!(FileRole::from_category("css"), Some(FileRole::Css));
        assert_eq!(FileRole::from_category("rng"), None);
    }

    #[test]
    fn a_layout_round_trips_through_tei() {
        let l = layout(sample());
        assert_eq!(FileLayout::parse(&l.to_tei()), Ok(l));
    }

    #[test]
    fn insertion_order_does_not_change_the_bytes() {
        let forward = layout(sample()).to_tei();
        let mut reversed = sample();
        reversed.reverse();
        assert_eq!(layout(reversed).to_tei(), forward);
        let mut rotated = sample();
        rotated.rotate_left(2);
        assert_eq!(layout(rotated).to_tei(), forward);
    }

    #[test]
    fn to_tei_writes_the_documented_shape() {
        let l = layout([entry("1553.xml", FileRole::Edition, b"abc")]);
        let want = format!(
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\">\n",
                "  <teiHeader>\n",
                "    <fileDesc>\n",
                "      <titleStmt><title>File layout</title></titleStmt>\n",
                "      <publicationStmt><p>Written by DaTEI.</p></publicationStmt>\n",
                "      <sourceDesc><p>The files of one edition, by logical path and SHA-256.</p></sourceDesc>\n",
                "    </fileDesc>\n",
                "  </teiHeader>\n",
                "  <text>\n",
                "    <body>\n",
                "      <listBibl type=\"file-layout\">\n",
                "        <bibl type=\"edition\"><ptr target=\"1553.xml\"/><idno type=\"sha256\">{}</idno></bibl>\n",
                "      </listBibl>\n",
                "    </body>\n",
                "  </text>\n",
                "</TEI>\n",
            ),
            ABC_SHA256
        );
        assert_eq!(l.to_tei(), want);
    }

    #[test]
    fn a_target_with_space_hash_and_non_ascii_round_trips() {
        let l = layout([entry("Briefe/Brief an Müller #1.xml", FileRole::Edition, b"x")]);
        let tei = l.to_tei();
        assert!(
            tei.contains(r#"<ptr target="Briefe/Brief%20an%20M%C3%BCller%20%231.xml"/>"#),
            "{tei}"
        );
        assert_eq!(FileLayout::parse(&tei), Ok(l));
    }

    #[test]
    fn entries_of_a_role_come_in_path_order() {
        let l = layout(sample());
        let editions: Vec<&str> = l.entries(FileRole::Edition).map(|e| e.path.as_str()).collect();
        assert_eq!(editions, ["1553.xml", "Briefe/BNR2.xml"]);
        let tocs: Vec<&str> = l.entries(FileRole::Toc).map(|e| e.path.as_str()).collect();
        assert_eq!(tocs, ["toc.xml"]);
    }

    #[test]
    fn by_path_finds_an_entry() {
        let l = layout(sample());
        let p = LogicalPath::new("odd/tei.odd").unwrap();
        assert_eq!(l.by_path(&p).map(|e| e.role), Some(FileRole::Odd));
        assert_eq!(l.all().count(), 8);
    }

    #[test]
    fn insert_refuses_a_duplicate_path() {
        let mut l = layout([entry("a.xml", FileRole::Edition, b"1")]);
        assert_eq!(
            l.insert(entry("a.xml", FileRole::Css, b"2")),
            Err(LayoutError::DuplicatePath { path: "a.xml".to_string() })
        );
    }

    #[test]
    fn insert_refuses_a_path_differing_only_by_ascii_case() {
        let mut l = layout([entry("Briefe/A.xml", FileRole::Edition, b"1")]);
        assert_eq!(
            l.insert(entry("briefe/a.xml", FileRole::Edition, b"2")),
            Err(LayoutError::CaseCollision {
                path: "briefe/a.xml".to_string(),
                existing: "Briefe/A.xml".to_string(),
            })
        );
    }

    #[test]
    fn parse_refuses_a_duplicate_path() {
        let xml = doc(&format!(
            "{}{}",
            bibl("edition", "a.xml", ABC_SHA256),
            bibl("odd", "a.xml", ABC_SHA256)
        ));
        assert_eq!(parse_err(&xml), LayoutError::DuplicatePath { path: "a.xml".to_string() });
    }

    #[test]
    fn parse_refuses_a_path_differing_only_by_ascii_case() {
        let xml = doc(&format!(
            "{}{}",
            bibl("edition", "a.xml", ABC_SHA256),
            bibl("edition", "A.xml", ABC_SHA256)
        ));
        assert_eq!(
            parse_err(&xml),
            LayoutError::CaseCollision { path: "A.xml".to_string(), existing: "a.xml".to_string() }
        );
    }

    #[test]
    fn parse_refuses_an_unknown_role() {
        let xml = doc(&bibl("schema", "a.rng", ABC_SHA256));
        assert_bad_entry(&xml, "a.rng", "unknown role `schema`");
    }

    #[test]
    fn parse_refuses_a_missing_role() {
        let xml = doc(&format!(
            r#"<bibl><ptr target="a.xml"/><idno type="sha256">{ABC_SHA256}</idno></bibl>"#
        ));
        assert_bad_entry(&xml, "a.xml", "no role");
    }

    #[test]
    fn parse_refuses_a_missing_ptr_naming_the_position() {
        let xml = doc(&format!(
            r#"{}<bibl type="css"><idno type="sha256">{ABC_SHA256}</idno></bibl>"#,
            bibl("edition", "a.xml", ABC_SHA256)
        ));
        assert_bad_entry(&xml, "#2", "no `ptr/@target`");
    }

    #[test]
    fn parse_refuses_a_ptr_without_target() {
        let xml = doc(&format!(
            r#"<bibl type="css"><ptr/><idno type="sha256">{ABC_SHA256}</idno></bibl>"#
        ));
        assert_bad_entry(&xml, "#1", "no `ptr/@target`");
    }

    #[test]
    fn parse_refuses_a_path_leaving_the_root() {
        let xml = doc(&bibl("edition", "../a.xml", ABC_SHA256));
        assert!(matches!(
            parse_err(&xml),
            LayoutError::BadPath { path, .. } if path == "../a.xml"
        ));
    }

    #[test]
    fn parse_refuses_a_leading_slash() {
        let xml = doc(&bibl("edition", "/a.xml", ABC_SHA256));
        assert!(matches!(
            parse_err(&xml),
            LayoutError::BadPath { path, .. } if path == "/a.xml"
        ));
    }

    #[test]
    fn parse_refuses_an_empty_segment() {
        let xml = doc(&bibl("edition", "a//b.xml", ABC_SHA256));
        assert!(matches!(
            parse_err(&xml),
            LayoutError::BadPath { path, .. } if path == "a//b.xml"
        ));
    }

    #[test]
    fn parse_refuses_an_encoded_dot_segment() {
        let xml = doc(&bibl("edition", "%2E/a.xml", ABC_SHA256));
        assert!(matches!(
            parse_err(&xml),
            LayoutError::BadPath { path, .. } if path == "%2E/a.xml"
        ));
    }

    #[test]
    fn parse_refuses_a_segment_decoding_to_a_slash() {
        let xml = doc(&bibl("edition", "a%2Fb.xml", ABC_SHA256));
        assert_bad_path(&xml, "a%2Fb.xml", ENCODED_SLASH);
    }

    #[test]
    fn parse_refuses_a_target_that_is_not_utf8() {
        let xml = doc(&bibl("edition", "a%FF.xml", ABC_SHA256));
        assert_bad_path(&xml, "a%FF.xml", NOT_UTF8);
    }

    #[test]
    fn an_entry_without_a_sha256_parses_and_round_trips_without_one() {
        let xml = doc(r#"<bibl type="edition"><ptr target="a.xml"/><idno type="md5">00</idno></bibl>"#);
        let l = FileLayout::parse(&xml).unwrap();
        let a = l.by_path(&LogicalPath::new("a.xml").unwrap()).unwrap();
        assert_eq!(a.hash, None);
        let tei = l.to_tei();
        assert!(tei.contains(r#"<bibl type="edition"><ptr target="a.xml"/></bibl>"#), "{tei}");
        assert_eq!(FileLayout::parse(&tei), Ok(l));
    }

    #[test]
    fn parse_refuses_an_upper_case_sha256() {
        let upper = ABC_SHA256.to_uppercase();
        let xml = doc(&bibl("edition", "a.xml", &upper));
        assert_bad_entry(
            &xml,
            "a.xml",
            &format!("malformed sha256 `{upper}`: {}", HashError::NotLowerHex),
        );
    }

    #[test]
    fn parse_refuses_a_sha256_of_the_wrong_length() {
        let xml = doc(&bibl("edition", "a.xml", "abc"));
        assert_bad_entry(
            &xml,
            "a.xml",
            &format!("malformed sha256 `abc`: {}", HashError::WrongLength { len: 3 }),
        );
    }

    #[test]
    fn parse_refuses_a_document_without_a_file_layout_list() {
        let xml =
            r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><listBibl type="other"/></body></text></TEI>"#;
        assert_eq!(parse_err(xml), LayoutError::NoFileLayout);
    }

    #[test]
    fn parse_refuses_a_file_layout_list_outside_the_tei_namespace() {
        let xml = r#"<TEI><text><body><listBibl type="file-layout"/></body></text></TEI>"#;
        assert_eq!(parse_err(xml), LayoutError::NoFileLayout);
    }

    #[test]
    fn parse_refuses_a_second_file_layout_list() {
        let list = format!(
            r#"<listBibl type="file-layout">{}</listBibl>"#,
            bibl("edition", "a.xml", ABC_SHA256)
        );
        let xml = format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>{list}{list}</body></text></TEI>"#);
        assert_eq!(parse_err(&xml), LayoutError::SecondFileLayout);
    }

    #[test]
    fn a_target_with_a_colon_and_ascii_punctuation_round_trips() {
        let l = layout([entry("x/a:b `{x}|^.xml", FileRole::Edition, b"x")]);
        let tei = l.to_tei();
        assert!(tei.contains(r#"<ptr target="x/a%3Ab%20%60%7Bx%7D%7C%5E.xml"/>"#), "{tei}");
        assert_eq!(FileLayout::parse(&tei), Ok(l));
    }

    #[test]
    fn an_encoded_drive_letter_is_refused() {
        let xml = doc(&bibl("edition", "a%3Ab.xml", ABC_SHA256));
        assert_bad_path(&xml, "a%3Ab.xml", "drive-letter");
    }

    #[test]
    fn a_plus_in_a_name_round_trips_as_itself() {
        let l = layout([entry("a+b.xml", FileRole::Edition, b"x")]);
        let tei = l.to_tei();
        assert!(tei.contains(r#"<ptr target="a+b.xml"/>"#), "{tei}");
        assert_eq!(FileLayout::parse(&tei), Ok(l));
    }

    #[test]
    fn a_literal_percent_escape_in_a_name_round_trips_encoded() {
        let l = layout([entry("a%2Fb.xml", FileRole::Edition, b"x")]);
        let tei = l.to_tei();
        assert!(tei.contains(r#"<ptr target="a%252Fb.xml"/>"#), "{tei}");
        assert_eq!(FileLayout::parse(&tei), Ok(l));
    }

    #[test]
    fn parse_refuses_a_malformed_percent_escape() {
        let xml = doc(&bibl("edition", "a%zz.xml", ABC_SHA256));
        assert_bad_path(&xml, "a%zz.xml", MALFORMED_ESCAPE);
        let xml = doc(&bibl("edition", "a%2", ABC_SHA256));
        assert_bad_path(&xml, "a%2", MALFORMED_ESCAPE);
    }

    #[test]
    fn parse_refuses_ill_formed_xml() {
        assert!(matches!(parse_err("<TEI><text>"), LayoutError::IllFormed { .. }));
    }
}
