//! Phase 1 of the ODD-to-CSS priority-preserving translation plan
//! (`docs/specs/2026-06-30-feat-odd-to-css-priority-preserving-translation-plan.md`).
//!
//! Drives `classify_models` end-to-end against real ODD strings so the
//! parser → analyser path is exercised together. Each test covers one
//! row of the acceptance contract spelled out in plan §Phase 1.

use std::fs;
use std::path::PathBuf;

use datei_core::odd::{classify_models, parse_odd, ModelGuard};

/// Path to a regression fixture in `tests/fixtures/`.
fn fixture_path(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/fixtures");
    p.push(name);
    p
}

/// Two `<model>`s on `<seg>`:
///   - `@type='verse'`
///   - `@type='prose'`
///
/// Same attribute, different values — mutually exclusive. The second
/// model needs NO guard because no TEI node can have `@type` set to
/// both literals simultaneously.
#[test]
fn mutually_exclusive_same_attr_different_values_emits_no_guard() {
    let odd = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="seg" mode="change">
                <model predicate="@type='verse'" behaviour="inline"/>
                <model predicate="@type='prose'" behaviour="inline"/>
            </elementSpec>
        </schemaSpec>
    </TEI>"##;
    let parsed = parse_odd(odd).unwrap();
    let cm = classify_models(&parsed);

    let guards = cm.by_element.get("seg").expect("seg present");
    assert_eq!(guards.len(), 2);
    assert_eq!(guards[0], ModelGuard::None, "first model has nothing earlier — must be None");
    assert_eq!(
        guards[1],
        ModelGuard::None,
        "same-attr different-value pair is mutually exclusive, no guard needed; got: {:?}",
        guards[1]
    );

    let attrs = cm.attrs_referenced.get("seg").expect("attrs present");
    assert!(attrs.contains("type"), "type referenced: {:?}", attrs);
}

/// The canonical CSS-cascade conflict the plan exists to solve:
/// two predicate-bearing models followed by an UNCONDITIONAL fallback.
/// The fallback must be guarded by marker classes for each earlier
/// predicate's attribute name.
#[test]
fn bare_rule_after_predicate_emits_marker_classes() {
    let odd = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="hi" mode="change">
                <model predicate="@rend='bold'"    behaviour="inline"/>
                <model predicate="@rend='smaller'" behaviour="inline"/>
                <model behaviour="inline"/>
            </elementSpec>
        </schemaSpec>
    </TEI>"##;
    let parsed = parse_odd(odd).unwrap();
    let cm = classify_models(&parsed);

    let guards = cm.by_element.get("hi").expect("hi present");
    assert_eq!(guards.len(), 3);
    assert_eq!(guards[0], ModelGuard::None);
    // Second predicate is `@rend='smaller'` and the earlier is
    // `@rend='bold'` — same attr, different value — mutually
    // exclusive, so no guard.
    assert_eq!(guards[1], ModelGuard::None);
    // Third (bare) model: must be guarded by `datei-no-rend` because
    // both earlier predicates restrict `@rend`. REQ-3.1: marker name
    // is the attribute name only, deduped across the two earlier
    // models that both reference `@rend`.
    match &guards[2] {
        ModelGuard::MarkerClasses(classes) => {
            assert_eq!(
                classes,
                &vec!["datei-no-rend".to_string()],
                "expected single deduped marker on attr 'rend'; got: {:?}",
                classes
            );
        }
        other => panic!("expected MarkerClasses, got: {:?}", other),
    }
}

/// Earlier `@type='verse'`, current `@rend='bold'` — different
/// attributes. Per the PRD's worked example (lines 451-490 of
/// `2026-06-30-odd-css-priority-translation-PRD.md`), cross-attribute
/// predicate-vs-predicate pairs do NOT emit a guard — both rules are
/// emitted plain and the CSS cascade resolves any actual overlap.
/// This intentionally diverges from strict first-match-wins for the
/// sake of keeping the preset CSS minimal and readable; see
/// `docs/specs/2026-06-30-minimal-css-dedup-plan.md` §"Problem B".
#[test]
fn cross_attribute_predicate_pair_emits_no_guard() {
    let odd = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="seg" mode="change">
                <model predicate="@type='verse'" behaviour="inline"/>
                <model predicate="@rend='bold'"  behaviour="inline"/>
            </elementSpec>
        </schemaSpec>
    </TEI>"##;
    let parsed = parse_odd(odd).unwrap();
    let cm = classify_models(&parsed);

    let guards = cm.by_element.get("seg").expect("seg present");
    assert_eq!(guards.len(), 2);
    assert_eq!(guards[0], ModelGuard::None);
    assert_eq!(
        guards[1],
        ModelGuard::None,
        "cross-attribute predicate-vs-predicate must emit no guard; got: {:?}",
        guards[1]
    );
}

/// Boolean composite predicates are unsupported (per
/// `predicate_css::predicate_to_css_selector`). The analyser must
/// classify the model as `Unanalysable` and not crash.
#[test]
fn complex_predicate_classified_unanalysable() {
    let odd = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="del" mode="change">
                <model predicate="@rend='erased' and @type='x'" behaviour="inline"/>
            </elementSpec>
        </schemaSpec>
    </TEI>"##;
    let parsed = parse_odd(odd).unwrap();
    let cm = classify_models(&parsed);

    let guards = cm.by_element.get("del").expect("del present");
    assert_eq!(guards.len(), 1);
    match &guards[0] {
        ModelGuard::Unanalysable { reason } => {
            assert!(
                reason.contains("unsupported predicate shape"),
                "expected reason to name shape; got: {}",
                reason
            );
        }
        other => panic!("expected Unanalysable, got: {:?}", other),
    }
}

/// `elementSpec` with NO `<model>` children must still appear in the
/// map (keyed lowercase) with an empty `Vec`, and contribute no
/// `attrs_referenced` entries beyond an empty set.
#[test]
fn no_models_returns_empty_map() {
    let odd = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="placeholder" mode="change"/>
        </schemaSpec>
    </TEI>"##;
    let parsed = parse_odd(odd).unwrap();
    let cm = classify_models(&parsed);

    let guards = cm.by_element.get("placeholder").expect("placeholder present");
    assert!(guards.is_empty(), "expected empty guards Vec, got: {:?}", guards);

    let attrs = cm.attrs_referenced.get("placeholder").expect("attrs key present");
    assert!(attrs.is_empty(), "expected empty attrs set, got: {:?}", attrs);
}

/// The PRD calls out the real ehkka.odd `<hi>` elementSpec terminal
/// pair (`not(@rendition)` / `@rendition`) as a NEGATIVE example —
/// both models are predicate-bearing, so the analyser must NOT classify
/// them as a bare-rule conflict. Verify by stating the conflict shape
/// inline (the real ODD lives under `assets/` and is not bundled with
/// tests).
#[test]
fn ehkka_fixture_terminal_pair_has_no_bare_rule_conflict() {
    let odd = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
        <schemaSpec ident="t">
            <elementSpec ident="hi" mode="change">
                <model predicate="not(@rendition)" behaviour="inline"/>
                <model predicate="@rendition"      behaviour="inline"/>
            </elementSpec>
        </schemaSpec>
    </TEI>"##;
    let parsed = parse_odd(odd).unwrap();
    let cm = classify_models(&parsed);

    let guards = cm.by_element.get("hi").expect("hi present");
    assert_eq!(guards.len(), 2);
    // First model is first — no earlier conflict.
    assert_eq!(guards[0], ModelGuard::None);
    // Second model (`@rendition`) does collide with earlier
    // `not(@rendition)` — a node either has or lacks @rendition, but
    // the analyser's conservative rule emits a `[data-rendition]`
    // guard (the inverse of `:not([data-rendition])`) to preserve
    // first-match-wins. The KEY assertion is that we did NOT classify
    // as MarkerClasses (which would indicate a bare-rule conflict).
    match &guards[1] {
        ModelGuard::MarkerClasses(c) => panic!(
            "ehkka terminal pair must not produce a marker-class guard; got classes: {:?}",
            c
        ),
        // NotSelectors or None are both acceptable here — the
        // analyser may opt to emit a `[data-rendition]` guard for
        // safety, or recognise the disjointness and emit None. The
        // contract this test enforces is "no bare-rule conflict".
        ModelGuard::NotSelectors(_) | ModelGuard::None => {}
        ModelGuard::Unanalysable { reason } => {
            panic!("ehkka terminal pair must not be Unanalysable; got reason: {}", reason);
        }
    }
}

/// Drive the dedicated DD-7 regression fixture through the analyser.
/// The fixture has two predicate models + one unconditional fallback
/// for `<hi>`, all on `@rend`. The fallback must produce a single
/// `datei-no-rend` marker (deduped from the two earlier @rend
/// predicates).
#[test]
fn dedicated_fixture_with_unconditional_fallback_emits_marker_classes() {
    let odd_path = fixture_path("hi_unconditional_fallback.odd");
    let odd_xml =
        fs::read_to_string(&odd_path).unwrap_or_else(|e| panic!("read fixture {}: {}", odd_path.display(), e));
    let parsed = parse_odd(&odd_xml).unwrap();
    let cm = classify_models(&parsed);

    let guards = cm.by_element.get("hi").expect("hi present");
    assert_eq!(guards.len(), 3, "expected three models; got: {:?}", guards);
    assert_eq!(guards[0], ModelGuard::None);
    assert_eq!(guards[1], ModelGuard::None); // same-attr different-value
    match &guards[2] {
        ModelGuard::MarkerClasses(classes) => {
            assert_eq!(
                classes,
                &vec!["datei-no-rend".to_string()],
                "fixture's terminal unconditional model must gate on datei-no-rend; got: {:?}",
                classes
            );
        }
        other => panic!("fixture's terminal unconditional model must be MarkerClasses; got: {:?}", other),
    }

    // attrs_referenced reflects only attrs touched by predicates.
    let attrs = cm.attrs_referenced.get("hi").expect("hi attrs present");
    assert!(attrs.contains("rend"), "rend referenced: {:?}", attrs);
    assert_eq!(attrs.len(), 1, "only 'rend' referenced; got: {:?}", attrs);
}
