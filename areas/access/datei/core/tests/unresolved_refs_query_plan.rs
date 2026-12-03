//! The unresolved-refs diagnostic must not degrade into a per-row
//! interval rescan.
//!
//! Its `NOT EXISTS` probe asks whether a node sits inside this file's
//! `<teiHeader>`. Left to itself the planner reads
//! `idx_nodes_source_doc_order` as a range scan on `doc_order`, and
//! because the probe is correlated it re-walks that range for every
//! candidate row: on a ~1M-node corpus the query stops returning
//! (measured >600s, versus 0.7s with the hint). The whole configurator
//! blocks, since the handler holds the connection.
//!
//! Read from source: the `INDEXED BY` is the fix, and a planner that
//! silently stops honouring it is what this pins.

use datei_core_testing::engine_source::read;

#[test]
fn the_teiheader_probe_is_pinned_to_an_equality_index() {
    let src = read("src/ir/db.rs");
    let at = src.find("pub fn list_unresolved_refs_for_view").expect("the diagnostic exists");
    let end = src[at..].find("\n    }\n").map(|o| at + o).expect("the function has an end");
    let body = &src[at..end];

    let probe = body.find("element_name = 'teiHeader'").expect("the probe is still here");
    let before = &body[..probe];
    assert!(
        before.contains("INDEXED BY idx_nodes_source_element_name"),
        "the teiHeader probe must be pinned to the (source_file_id, \
         element_name) index — without it the planner range-scans \
         doc_order per candidate row and the query never returns:\n{body}"
    );
}

/// The hinted index has to exist, or SQLite refuses the statement
/// outright rather than falling back.
#[test]
fn the_hinted_index_is_declared() {
    let schema = read("src/ir/schema.rs");
    assert!(
        schema.contains("idx_nodes_source_element_name") && schema.contains("ON nodes(source_file_id, element_name)"),
        "an INDEXED BY naming a missing index makes the query an error"
    );
}
