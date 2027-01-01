//! The search-string engine end to end: each XML fragment is loaded into
//! a temp IR, walked under the default profile or an override, and its
//! strings compared with the expected ones. The scenarios: line, page and
//! column breaks inside and between words (case b); typographic markup and
//! qualifiers (c); editorial and genetic variants (d, e); `choice` with an
//! abbreviation mark (f); reading combinations under the cap (g, h, n);
//! word, private-use and standalone characters (j, k, l); canonical
//! equivalence (m); whitespace dropped by load (o); plus rule defaults,
//! join hyphens, the indexed scope, the stored profile, unit boundaries
//! inside a segment and the reach of `trim = after`.
//!
//! Notation: a segment is its strings joined by ` | `, a string its
//! diplomatic tokens joined by single spaces.

use datei_store_build::ir::search_profile::{Rule, SearchProfile};
use datei_store_build::ir::search_strings::{
    for_each_search_string, AncestorSets, ReadingLabel, ReadingRole, Token, WindowSets,
};
use datei_store_build::ir::types::NodeId;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build_testing::support;
use tempfile::TempDir;

struct Emitted {
    segment_seq: u32,
    unit: i64,
    last_unit: i64,
    anchor: Option<NodeId>,
    readings: Vec<ReadingLabel>,
    tokens: Vec<Token>,
    norm_tokens: Vec<Token>,
    combinations: u64,
    capped: bool,
}

struct Run {
    strings: Vec<Emitted>,
    sets: AncestorSets,
}

impl Run {
    /// One entry per segment, in the cases-doc notation.
    fn segments(&self) -> Vec<String> {
        self.segments_by(|t| t.diplomatic.clone())
    }

    fn normalized(&self) -> Vec<String> {
        self.segments_by(|t| t.normalized.clone())
    }

    fn segments_by(&self, form: impl Fn(&Token) -> String) -> Vec<String> {
        let mut out: Vec<(u32, Vec<String>)> = Vec::new();
        for s in &self.strings {
            let text = s.tokens.iter().map(&form).collect::<Vec<_>>().join(" ");
            match out.last_mut() {
                Some((seq, alts)) if *seq == s.segment_seq => alts.push(text),
                _ => out.push((s.segment_seq, vec![text])),
            }
        }
        out.into_iter().map(|(_, alts)| alts.join(" | ")).collect()
    }

    /// The atoms of the ancestor sets of every span of the token `form`.
    fn token_atoms(&self, form: &str) -> Vec<String> {
        let token = self
            .strings
            .iter()
            .flat_map(|s| &s.tokens)
            .find(|t| t.diplomatic == form)
            .unwrap_or_else(|| panic!("no token {form:?}"));
        let mut atoms: Vec<String> = token
            .spans
            .iter()
            .flat_map(|sp| &self.sets.sets()[sp.ancestor_set_id as usize])
            .map(|&a| self.sets.atoms()[a as usize].clone())
            .collect();
        atoms.sort();
        atoms.dedup();
        atoms
    }
}

/// `body` wrapped in a minimal TEI document.
fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

/// Loads `xml` (strict whitespace, the default) into a fresh IR with one
/// view binding it. `configure` adjusts the view's config before the
/// route map is rebuilt; `whole` makes the view one unit.
fn load(xml: &str, configure: impl FnOnce(&rusqlite::Connection, ViewId, i64)) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("case.xml").unwrap(),
            "case.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &ConflictMap::default()).expect("load");
    let view = db.ensure_view("Case").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        configure(tx.conn(), view, sf.0);
        Ok(())
    })
    .expect("configure");
    db.rebuild_route_map(view).expect("route map");
    (dir, db, view)
}

fn whole(conn: &rusqlite::Connection, view: ViewId, _sf: i64) {
    conn.execute(
        "UPDATE view_config SET value = 'none' WHERE view_id = ?1 AND key = 'view.chunking'",
        [view.0],
    )
    .expect("chunking none");
}

/// A view split per file at `element`.
fn split_at(element: &'static str) -> impl FnOnce(&rusqlite::Connection, ViewId, i64) {
    move |conn, view, sf| {
        for (key, value) in [("mode", "per_element"), ("split_element", element)] {
            conn.execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                rusqlite::params![view.0, format!("split_config.{sf}.{key}"), value],
            )
            .expect("split config");
        }
    }
}

fn walk(db: &mut IrDb, view: ViewId, profile: Option<&SearchProfile>) -> Run {
    db.with_lifecycle_tx(|tx| {
        let profile = match profile {
            Some(p) => p.clone(),
            None => IrDb::get_search_profile_in_conn(tx.conn())?,
        };
        let mut sets = AncestorSets::default();
        let mut strings = Vec::new();
        for_each_search_string(tx.conn(), view, &profile, &mut sets, &mut WindowSets::default(), |s| {
            strings.push(Emitted {
                segment_seq: s.segment_seq,
                unit: s.unit,
                last_unit: s.last_unit,
                anchor: s.anchor_node_id,
                readings: s.readings.to_vec(),
                tokens: s.tokens.to_vec(),
                norm_tokens: s.norm_tokens.to_vec(),
                combinations: s.combinations,
                capped: s.capped,
            });
            Ok::<(), IrError>(())
        })?;
        Ok(Run { strings, sets })
    })
    .expect("walk")
}

/// The engine's strings for `body` in a whole-unit view.
fn run(body: &str, profile: Option<&SearchProfile>) -> Run {
    let (_dir, mut db, view) = load(&tei(body), whole);
    walk(&mut db, view, profile)
}

/// [`run`] under a declaration that makes the forms of each `choice` readings.
fn run_choice_readings(body: &str) -> Run {
    let (_dir, mut db, view) = load(&tei(body), whole);
    db.with_lifecycle_tx(|tx| support::choices_as_readings(tx.conn()))
        .expect("choice readings");
    walk(&mut db, view, None)
}

fn default_run(body: &str) -> Vec<String> {
    run(body, None).segments()
}

/// The default profile without the rules `drop` selects, plus the rules,
/// characters and substitutions of the TOML `extra`; validated.
fn overridden(drop: impl Fn(&Rule) -> bool, extra: &str) -> SearchProfile {
    let mut p = SearchProfile::default_profile();
    p.rule.retain(|r| !drop(r));
    let extra: SearchProfile = toml::from_str(&format!("version = 1\n{extra}")).expect("toml");
    p.rule.extend(extra.rule);
    p.substitution.extend(extra.substitution);
    p.chars.extra_word_chars.extend(extra.chars.extra_word_chars);
    p.chars.standalone_chars.extend(extra.chars.standalone_chars);
    p.validate().expect("valid override");
    p
}

fn lb_break_no(r: &Rule) -> bool {
    r.element == "lb" && r.attr.as_ref().is_some_and(|a| a.name == "break")
}

#[test]
fn case_a_pretokenized_w() {
    assert_eq!(
        default_run("<p><w>Text</w> <w>zur</w> <w>beigelegten</w> <w>Skizze:</w></p>"),
        ["text zur beigelegten skizze"]
    );
}

#[test]
fn case_b1_line_breaks() {
    assert_eq!(
        default_run(
            "<p>y la tierra era<lb n=\"N005\"/>vazia</p>\n\
             <p>tier<lb break=\"no\" rend=\"nohyphen\"/>ra</p>\n\
             <p>tier-<lb break=\"no\"/>ra</p>\n\
             <p>al<lb break=\"no\"/> huerto</p>"
        ),
        ["y la tierra era vazia", "tierra", "tierra", "alhuerto"]
    );
}

#[test]
fn case_b1_whitespace_beside_a_break_inside_a_word_ends_no_token() {
    for (body, word) in [
        ("Glocken\n<lb break=\"no\"/>\nseil", "glockenseil"),
        ("Kirch<lb break=\"no\"/>\nturm", "kirchturm"),
        ("Wetter\n<lb break=\"no\"/>hahn", "wetterhahn"),
        ("Kirch<lb break=\"no\"/>gang", "kirchgang"),
        ("tier-\n<lb break=\"no\"/>\nra", "tierra"),
        ("Rat\n<pb break=\"no\" n=\"2\"/>\nhaus", "rathaus"),
        ("Hand\n<cb break=\"no\"/>\nschuh", "handschuh"),
        ("<w>Fenster\n<lb/>\nbank</w>", "fensterbank"),
        ("<w>Fenster\n<pb/>\nbank</w>", "fensterbank"),
        ("<w>Fenster\n<cb/>\nbank</w>", "fensterbank"),
    ] {
        assert_eq!(default_run(&format!("<p>{body}</p>")), [word], "{body}");
    }
    assert_eq!(
        default_run("<p>Dach\n<lb/>\nboden <lb break=\"yes\"/> alt</p>"),
        ["dach boden alt"]
    );
}

#[test]
fn case_b2_line_break_on_its_own_line() {
    let p = overridden(
        lb_break_no,
        "[[rule]]\nelement = \"lb\"\nattr = { name = \"break\", equals = \"no\" }\n\
         kind = \"join\"\ntrim = \"both\"\n",
    );
    let r = run("<p>tier\n    <lb break=\"no\"/>\nra</p>", Some(&p));
    assert_eq!(r.segments(), ["tierra"]);
}

#[test]
fn case_b3_page_and_column_break_inside_a_word() {
    assert_eq!(
        default_run(
            "<p>Wort<pb n=\"12\"/>bruch    ver<pb n=\"13\" break=\"no\"/>gessen    \
             Spal<cb break=\"no\"/>te</p>"
        ),
        ["wort bruch vergessen spalte"]
    );
}

#[test]
fn case_b3_chunk_boundary_never_inside_a_token() {
    // The view splits at `pb`; the first chunk absorbs the content before
    // pb 12, so the boundary is pb 13, inside `vergessen`.
    let xml = tei("<p>Wort<pb n=\"12\"/>bruch    ver<pb n=\"13\" break=\"no\"/>gessen    \
         Spal<cb break=\"no\"/>te</p>");
    let (_dir, mut db, view) = load(&xml, split_at("pb"));
    let r = walk(&mut db, view, None);
    assert_eq!(r.segments(), ["wort bruch vergessen", "spalte"]);
    let units: Vec<(u32, i64)> = r.strings.iter().map(|s| (s.segment_seq, s.unit)).collect();
    assert_eq!(units, [(0, 0), (1, 1)]);
    assert!(r.strings[0].anchor.is_some());
    assert_eq!(r.strings[0].anchor, r.strings[1].anchor);
}

#[test]
fn case_b4_line_break_inside_w() {
    assert_eq!(default_run("<p><w>tier<lb/>ra</w></p>"), ["tierra"]);
}

#[test]
fn case_b5_line_break_without_break_attribute() {
    assert_eq!(default_run("<p>tier<lb rend=\"nohyphen\"/>ra</p>"), ["tier ra"]);
    let p = overridden(
        |_| false,
        "[[rule]]\nelement = \"lb\"\nattr = { name = \"rend\", equals = \"nohyphen\" }\n\
         kind = \"join\"\ntrim = \"both\"\n",
    );
    let r = run("<p>tier<lb rend=\"nohyphen\"/>ra</p>", Some(&p));
    assert_eq!(r.segments(), ["tierra"]);
    let both = run("<p>tier<lb break=\"no\" rend=\"nohyphen\"/>ra</p>", Some(&p));
    assert_eq!(both.segments(), ["tierra"]);
}

const CASE_C: &str = "<p><w>11<hi rend=\"superscript\">ten</hi></w></p>\n\
     <p><lb/><hi rend=\"OrnamentalCapLetter\">E</hi>n prinçipio</p>\n\
     <lg><l><seg type=\"Initiale\">I</seg>ST zwiuel</l></lg>";

#[test]
fn case_c_typographic_markup_inside_a_word() {
    assert_eq!(default_run(CASE_C), ["11ten", "en prinçipio", "ist zwiuel"]);
}

#[test]
fn case_c2_qualifier() {
    let p = overridden(|_| false, "[[rule]]\nelement = \"hi\"\nkind = \"join\"\nqualifier = \"rend\"\n");
    let r = run(CASE_C, Some(&p));
    assert_eq!(r.segments(), ["11ten", "en prinçipio", "ist zwiuel"]);
    assert!(r.token_atoms("11ten").contains(&"hi@rend=superscript".to_string()));
    assert!(r.token_atoms("en").contains(&"hi@rend=OrnamentalCapLetter".to_string()));
    assert!(!r.token_atoms("prinçipio").iter().any(|a| a.contains('@')));
}

#[test]
fn case_d_editorial_interventions_inside_a_word() {
    assert_eq!(
        default_run(
            "<p><w>Mon<supplied>a</supplied>te</w></p>\n\
             <p><w>bewerchstelli<surplus>lli</surplus>gen</w></p>\n\
             <p><w>id<unclear>een</unclear>mäßig.</w></p>\n\
             <p><w>Br<gap extent=\"1 character\"/>hlg.</w></p>"
        ),
        [
            "monte",
            "bewerchstellilligen | bewerchstelligen",
            "ideenmäßig",
            "br hlg",
        ]
    );
}

#[test]
fn case_e_genetic_layers() {
    assert_eq!(
        default_run(
            "<p><w>a<del>l</del>s</w></p>\n\
             <p><w>Ihre<add>n</add></w></p>\n\
             <p><del><w>Text</w> <w>zur</w></del> <w>In</w> <w>banger</w></p>\n\
             <lg><l>der mac <subst><del>dennoc*</del><add>dennoch</add></subst> weſen</l></lg>"
        ),
        [
            "als | as",
            "ihren | ihre",
            "text zur in banger | in banger",
            "der mac dennoc weſen | der mac dennoch weſen",
        ]
    );
}

#[test]
fn case_f_choice_with_abbreviation_mark() {
    assert_eq!(
        default_run(
            "<lg><l><seg type=\"Initiale\">I</seg>ST zwiuel h<choice>\n    \
             <am>\u{309}</am>\n    <ex>er</ex>\n</choice>zen nahgebur</l></lg>"
        ),
        ["ist zwiuel herzen nahgebur"]
    );
}

const PAIRS: [(&str, &str); 5] = [
    ("vnd", "und"),
    ("vf", "uf"),
    ("vil", "uil"),
    ("ivncfrouwe", "junkfrouwe"),
    ("gůt", "guot"),
];

/// A line of `n` two-way `choice` points and the strings expected for it:
/// both uniform strings, then the mixed combinations lexicographically.
fn choices(n: usize) -> (String, Vec<String>) {
    let line = PAIRS[..n]
        .iter()
        .map(|(o, r)| format!("<choice><orig>{o}</orig><reg>{r}</reg></choice>"))
        .collect::<Vec<_>>()
        .join(" ");
    let string = |bits: usize| {
        (0..n)
            .map(|i| {
                let (o, r) = PAIRS[i];
                if (bits >> (n - 1 - i)) & 1 == 0 {
                    o
                } else {
                    r
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let all = (1 << n) - 1;
    let mut order = vec![0, all];
    order.extend(1..all);
    (
        format!("<lg><l>{line}</l></lg>"),
        order.into_iter().take(16).map(string).collect(),
    )
}

#[test]
fn case_g1_combinations_within_the_cap() {
    let (body, expected) = choices(4);
    let r = run_choice_readings(&body);
    assert_eq!(r.segments(), [expected.join(" | ")]);
    assert_eq!(r.strings.len(), 16);
    assert!(r.strings.iter().all(|s| s.combinations == 16 && !s.capped));
}

#[test]
fn case_g2_combinations_above_the_cap() {
    let (body, expected) = choices(5);
    let r = run_choice_readings(&body);
    assert_eq!(r.segments(), [expected.join(" | ")]);
    assert_eq!(r.strings.len(), 16);
    assert!(r.strings.iter().all(|s| s.combinations == 32 && s.capped));
}

#[test]
fn case_g3_three_readings() {
    assert_eq!(
        default_run("<lg><l>der <app><lem>helt</lem><rdg>hêlt</rdg><rdg>heilt</rdg></app> sprach</l></lg>"),
        ["der helt sprach | der hêlt sprach | der heilt sprach"]
    );
}

#[test]
fn case_h_inline_apparatus() {
    let r = run(
        "<lg><l>sprach <app><lem wit=\"#D\">Also</lem><rdg wit=\"#G\">Aldo</rdg></app> er</l></lg>",
        None,
    );
    assert_eq!(r.segments(), ["sprach also er | sprach aldo er"]);
    let label = |element: &str, wit: &str| ReadingLabel {
        element: element.into(),
        role: ReadingRole::Reading,
        wit: Some(wit.into()),
    };
    assert_eq!(r.strings[0].readings, [label("lem", "#D")]);
    assert_eq!(r.strings[1].readings, [label("rdg", "#G")]);
}

#[test]
fn case_j_apostrophe_as_a_word_character() {
    let body = "<p>l'homme et l'esprit</p>";
    assert_eq!(default_run(body), ["l homme et l esprit"]);
    let p = overridden(|_| false, "[chars]\nextra_word_chars = [\"'\"]\n");
    assert_eq!(run(body, Some(&p)).segments(), ["l'homme et l'esprit"]);
}

#[test]
fn case_k_private_use_character() {
    let body = "<lg><l>der &#xE5DC;ein</l></lg>";
    assert_eq!(default_run(body), ["der \u{E5DC}ein"]);
    let p = overridden(|_| false, "[[substitution]]\nfrom = \"\u{E5DC}\"\nto = \"s\"\n");
    let r = run(body, Some(&p));
    assert_eq!(r.segments(), ["der \u{E5DC}ein"]);
    assert_eq!(r.normalized(), ["der sein"]);
}

#[test]
fn case_l_standalone_character() {
    let body = "<p>Petrus⁊Paulus</p>";
    assert_eq!(default_run(body), ["petrus paulus"]);
    let p = overridden(
        |_| false,
        "[chars]\nstandalone_chars = [\"⁊\"]\n[[substitution]]\nfrom = \"⁊\"\nto = \"et\"\n",
    );
    let r = run(body, Some(&p));
    assert_eq!(r.segments(), ["petrus ⁊ paulus"]);
    assert_eq!(r.normalized(), ["petrus et paulus"]);
}

#[test]
fn case_m_canonical_equivalence() {
    let nfc = run("<p>En prin\u{e7}ipio</p>", None);
    let nfd = run("<p>En princ\u{327}ipio</p>", None);
    assert_eq!(nfc.segments(), ["en prinçipio"]);
    assert_eq!(nfd.segments(), nfc.segments());
    assert_eq!(nfd.normalized(), nfc.normalized());
}

#[test]
fn case_n_nested_variant_points() {
    let r = run_choice_readings(
        "<lg><l><app><lem>der <choice><orig>helt</orig><reg>held</reg></choice></lem>\
         <rdg>die frouwe</rdg></app> sprach</l></lg>",
    );
    assert_eq!(r.segments(), ["der helt sprach | die frouwe sprach | der held sprach"]);
    assert!(r.strings.iter().all(|s| s.combinations == 3 && !s.capped));
}

#[test]
fn case_o_whitespace_dropped_by_strict_load() {
    assert_eq!(
        default_run(
            "<p><persName>Gottfried</persName> <persName>Keller</persName> schrieb\n  \
             <hi>Haus</hi>\n  <hi>Tür</hi></p>"
        ),
        ["gottfried keller schrieb haus tür"]
    );
}

#[test]
fn element_without_a_rule_is_join() {
    assert_eq!(default_run("<p>Got<foo>t</foo>fried</p>"), ["gottfried"]);
}

#[test]
fn join_hyphen_dropped_before_an_empty_join_element() {
    assert_eq!(default_run("<p>tier-<lb break=\"no\"/>ra</p>"), ["tierra"]);
}

#[test]
fn join_hyphen_kept_before_a_non_empty_join_element() {
    let r = run("<p>tier-<hi>ra</hi></p>", None);
    assert_eq!(r.segments(), ["tier ra"]);
    let tokens = &r.strings[0].tokens;
    assert_eq!(tokens[0].diplomatic, "tier");
    // The hyphen is source text after `tier`: the token's span ends before it.
    let end = tokens[0].spans.iter().map(|s| s.char_end).max().expect("span");
    assert_eq!(end, 4);
    assert!(tokens.iter().all(|t| t.diplomatic != "tierra"));
}

#[test]
fn only_front_and_body_texts_are_indexed() {
    let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><title>headertext</title></fileDesc></teiHeader><text><front><p>fronttext</p></front><group><text><body><p>firstbody</p></body></text><text><body><p>secondbody</p></body></text></group><back><p>backtext</p></back></text></TEI>"#;
    let (_dir, mut db, view) = load(xml, whole);
    let r = walk(&mut db, view, None);
    let all: Vec<String> = r.segments().join(" | ").split(" | ").map(str::to_owned).collect();
    for covered in ["fronttext", "firstbody", "secondbody"] {
        assert!(all.iter().any(|s| s == covered), "{covered} missing: {all:?}");
    }
    for hidden in ["headertext", "backtext"] {
        assert!(all.iter().all(|s| !s.contains(hidden)), "{hidden} indexed");
    }
}

#[test]
fn project_without_a_stored_profile_uses_the_default_profile() {
    let body = "<p>tier-<lb break=\"no\"/>ra <del>x</del> y<lb/>z</p>";
    let (_dir, mut db, view) = load(&tei(body), whole);
    let resolved = walk(&mut db, view, None).segments();
    let default = walk(&mut db, view, Some(&SearchProfile::default_profile())).segments();
    assert_eq!(resolved, default);

    let other = overridden(
        |r| r.element == "lb" && r.attr.is_none() && r.ancestor.is_none(),
        "[[rule]]\nelement = \"lb\"\nkind = \"join\"\n",
    );
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), &other))
        .expect("store profile");
    let stored = walk(&mut db, view, None).segments();
    assert_ne!(stored, default);
    assert_eq!(stored, walk(&mut db, view, Some(&other)).segments());
}

/// The segments of `body` with each string's unit and the unit of its
/// last character.
fn units_of(body: &str, configure: impl FnOnce(&rusqlite::Connection, ViewId, i64)) -> Vec<(String, i64, i64)> {
    let (_dir, mut db, view) = load(&tei(body), configure);
    let r = walk(&mut db, view, None);
    r.segments()
        .into_iter()
        .zip(&r.strings)
        .map(|(text, s)| (text, s.unit, s.last_unit))
        .collect()
}

#[test]
fn unit_boundary_at_a_token_boundary_ends_the_segment_there() {
    assert_eq!(
        units_of("<p><anchor/>foo <anchor/>bar baz</p>", split_at("anchor")),
        [("foo".to_string(), 0, 0), ("bar baz".to_string(), 1, 1)]
    );
}

#[test]
fn unit_boundary_inside_a_token_ends_the_segment_after_it() {
    assert_eq!(
        units_of("<p><anchor/>foo<anchor/>bar baz</p>", split_at("anchor")),
        [("foobar".to_string(), 0, 1), ("baz".to_string(), 1, 1)]
    );
}

/// Container chunking, one chunk per `div`.
fn container(conn: &rusqlite::Connection, view: ViewId, _sf: i64) {
    conn.execute(
        "UPDATE view_config SET value = 'container' \
         WHERE view_id = ?1 AND key = 'view.chunking'",
        [view.0],
    )
    .expect("chunking container");
    conn.execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'container.element', 'div')",
        [view.0],
    )
    .expect("container element");
}

#[test]
fn unit_boundary_stays_pending_when_the_flow_returns_to_the_first_unit() {
    // Container chunks nest: the outer `div` is chunk 0, the inner one
    // chunk 1. `abc` starts in chunk 0, crosses both boundaries and ends
    // in chunk 0.
    assert_eq!(
        units_of("<div><p>a<div>b</div>c d</p></div>", container),
        [("abc".to_string(), 0, 0), ("d".to_string(), 0, 0)]
    );
}

#[test]
fn a_variant_point_outside_every_container_chunk_is_not_indexed() {
    // The `choice` lies in no chunk, though its first leaf `x` does: a
    // container view places an element at its start tag.
    assert_eq!(
        units_of("<choice><orig><div>x</div></orig><reg>y</reg></choice>", container),
        []
    );
}

#[test]
fn a_chunk_inside_a_supplied_element_outside_every_chunk_is_read_by_the_normalized_sequence() {
    let body = "<div>ante</div><supplied><div>semen</div></supplied><div>post</div>";
    let (_dir, mut db, view) = load(&tei(body), container);
    let words = |tokens: &[Token]| tokens.iter().map(|t| t.normalized.clone()).collect::<Vec<_>>().join(" ");
    let found: Vec<(i64, String, String)> = walk(&mut db, view, None)
        .strings
        .iter()
        .map(|s| (s.unit, words(&s.tokens), words(&s.norm_tokens)))
        .collect();
    let row = |unit, source: &str, normalized: &str| (unit, source.to_string(), normalized.to_string());
    assert_eq!(found, [row(0, "ante", "ante"), row(1, "", "semen"), row(2, "post", "post")]);
}

#[test]
fn trim_after_reaches_only_the_text_right_after_the_element() {
    let p = overridden(
        lb_break_no,
        "[[rule]]\nelement = \"lb\"\nattr = { name = \"break\", equals = \"no\" }\n\
         kind = \"join\"\ntrim = \"after\"\n",
    );
    assert_eq!(run("<p>tier<lb break=\"no\"/> ra</p>", Some(&p)).segments(), ["tierra"]);
    assert_eq!(
        run("<p>tier<lb break=\"no\"/><anchor/> ra</p>", Some(&p)).segments(),
        ["tier ra"]
    );
}
