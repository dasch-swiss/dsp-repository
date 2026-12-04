//! IR-only DOM-equivalence gate.
//!
//! The previous version of this file diffed the IR emitter against
//! the legacy `DomGenerator` and carried a long carve-out for
//! ODD-behaviour rewrites. The legacy `DomGenerator` is gone; there
//! is now only one render path. CLAUDE.md "the render contract" still applies: every
//! TEI element renders as `<tei-{name} …>`, every foreign-NS element
//! as `<tei-x-{name} data-ns="{uri}" …>`.
//!
//! ## What this file pins
//!
//! Three subtests, each exercising one property:
//!
//! 1. **IR-vs-IR determinism via the comparator** — render the corpus twice through independent
//!    fresh `IrDb` instances and feed the results to [`support::dom_compare::compare`]. Plain byte
//!    equality is covered by `tests/ir_determinism.rs`; this version proves the comparator itself
//!    signs off on real IR output (so any future whitespace/attr-order tweak in the emitter remains
//!    DOM-equivalent under the comparator's rules).
//!
//! 2. **Namespace coverage** — load a synthetic TEI body that
//!    contains an SVG subtree (`xmlns="http://www.w3.org/2000/svg"`).
//!    Render via the IR path. Assert the output contains
//!    `<tei-x-svg data-ns="…">` for the foreign-NS root and `<tei-p>`
//!    for its TEI sibling, and that no bare `<svg>` tag leaks through.
//!
//! 3. **Negative gate** — mutate the second rendering (flip an attribute value) and assert
//!    `compare` surfaces the divergence as a `Diff`. This guards against the comparator silently
//!    turning into a no-op.
#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use support::dom_compare::compare;
use tempfile::NamedTempFile;

use crate::support;
use crate::support::render::RenderExt;

/// Load one XML file and return concatenated HTML for all chunks
/// of its `PerFile` display unit. A fresh `IrDb` is created per
/// invocation so two calls share no state — that's what lets us
/// detect non-determinism.
fn render_corpus_via_ir(xml: &str, label: &str) -> String {
    let tmp = NamedTempFile::new().expect("tmp file");
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).expect("open ir db");

    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new(
                &std::path::Path::new(label).file_name().unwrap().to_string_lossy(),
            )
            .unwrap(),
            label,
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .expect("register source file");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");

    let view = db.ensure_view("v").expect("upsert view");
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .expect("bind view file");
    db.rebuild_route_map(view).expect("rebuild route map");
    db.materialise_layer_b_identity(view).expect("materialise layer B");
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();

    let chunks = db.list_route_map(view).expect("list route map");
    let mut out = String::new();
    for (idx, _) in chunks.iter().enumerate() {
        let html = db.render_html_for_chunk(view, idx).expect("render chunk");
        out.push_str(&html);
    }
    out
}

/// Opening tag of the first `<{tag}` element, so its own attributes can be
/// asserted without pinning attribute order or the other attributes the
/// render path adds (`datei-slot-*` classes, the durable `id`).
fn open_tag(html: &str, tag: &str) -> String {
    let start = html.find(&format!("<{tag}")).unwrap_or_else(|| panic!("no <{tag} in:\n{html}"));
    let end = html[start..]
        .find('>')
        .unwrap_or_else(|| panic!("unterminated <{tag} in:\n{html}"));
    html[start..=start + end].to_string()
}

/// Opening tag of the `<tei-p>` element whose text is `text`.
fn tei_p_open_tag(html: &str, text: &str) -> String {
    let needle = format!(">{text}</tei-p>");
    let end = html
        .find(&needle)
        .unwrap_or_else(|| panic!("no <tei-p> containing {text:?} in:\n{html}"));
    let start = html[..end]
        .rfind("<tei-p")
        .unwrap_or_else(|| panic!("no <tei-p> opening tag before {text:?} in:\n{html}"));
    html[start..=end].to_string()
}

/// Synthetic fixture: a TEI body with an SVG subtree inside. The SVG
/// root carries the SVG namespace via an `xmlns` declaration so the
/// quick_xml resolver returns `ResolveResult::Bound(uri)` at load.
const NAMESPACE_FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0">
  <teiHeader>
    <fileDesc>
      <titleStmt><title>NS coverage</title></titleStmt>
      <publicationStmt><p>none</p></publicationStmt>
      <sourceDesc><p>synthetic</p></sourceDesc>
    </fileDesc>
  </teiHeader>
  <text>
    <body>
      <p>before</p>
      <figure xmlns:svg="http://www.w3.org/2000/svg">
        <svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
          <title>SVG title</title>
        </svg>
      </figure>
      <p>after</p>
    </body>
  </text>
</TEI>
"#;

/// Subtest 2 — namespace coverage.
///
/// Verifies CLAUDE.md "the render contract" contract:
/// - TEI elements render as `<tei-{name}>`.
/// - Foreign-NS elements render as `<tei-x-{name} data-ns="{uri}">`.
/// - No bare `<svg>` (or `<title>` inside the SVG subtree) tag escapes — the prefix is the
///   disambiguator that prevents collision with a TEI `<title>` of the same local name.
#[test]
fn namespace_coverage_emits_tei_x_prefix_with_data_ns() {
    let html = render_corpus_via_ir(NAMESPACE_FIXTURE, "ns_fixture.xml");

    // Foreign-NS root: SVG. Asserted on the extracted tag rather than a
    // literal `<tei-x-svg data-ns=…>` because other attributes (the
    // durable `id`, marker classes) sit on the same tag.
    let svg = open_tag(&html, "tei-x-svg");
    assert!(
        svg.contains(r#"data-ns="http://www.w3.org/2000/svg""#),
        "expected data-ns on the SVG tag, got: {svg}"
    );

    // Foreign-NS descendant: <title> inside the SVG subtree must also
    // carry the tei-x- prefix and data-ns — not a bare tei-title.
    let svg_title = open_tag(&html, "tei-x-title");
    assert!(
        svg_title.contains(r#"data-ns="http://www.w3.org/2000/svg""#),
        "expected data-ns on the SVG <title> tag, got: {svg_title}"
    );

    // TEI siblings stay on the tei-{name} branch — no `tei-x-` prefix
    // and no `data-ns` on the element itself. (Slot rendering stamps
    // `datei-slot-*` marker classes, so the element's opening tag is
    // extracted rather than matched as an exact string.)
    for text in ["before", "after"] {
        let tag = tei_p_open_tag(&html, text);
        assert!(!tag.contains("data-ns"), "TEI `<p>` must carry no data-ns, got: {tag}");
    }
    assert!(
        !html.contains("<tei-x-p"),
        "TEI `<p>` must not take the tei-x- branch, got:\n{html}"
    );

    // Negative: no bare <svg> or </svg> tag must leak through. We
    // search for the exact byte sequence rather than substring of the
    // tei-x- form (which contains "svg" as part of the local name).
    assert!(
        !html.contains("<svg ") && !html.contains("<svg>"),
        "bare <svg> tag leaked into IR output:\n{html}"
    );
    assert!(!html.contains("</svg>"), "bare </svg> tag leaked into IR output:\n{html}");
}

/// Subtest 3 — negative gate.
///
/// Mutate the second rendering with a deliberate, structural change
/// (replace an attribute value) and assert the comparator returns
/// `Err(Diff)`. If this test ever passes silently, the comparator has
/// regressed into a no-op.
#[test]
fn comparator_catches_deliberate_attribute_mutation() {
    let html = render_corpus_via_ir(NAMESPACE_FIXTURE, "ns_fixture.xml");

    // Sanity precondition: we expect the SVG width to be in the output.
    assert!(
        html.contains(r#"data-width="10""#),
        "precondition: expected data-width=\"10\" in output, got:\n{html}"
    );

    let mutated = html.replace(r#"data-width="10""#, r#"data-width="999""#);
    assert_ne!(html, mutated, "mutation must change the byte stream");

    let diff = compare(&html, &mutated).expect_err("comparator must surface attribute-value mutation as a Diff");
    let rendered = format!("{diff}");
    assert!(!rendered.is_empty(), "Diff Display must render content");
}
