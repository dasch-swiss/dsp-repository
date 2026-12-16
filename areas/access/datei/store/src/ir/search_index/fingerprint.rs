//! The fingerprint of the search index: a SHA-256 over every input the
//! index is built from, in a canonical encoding, taken in named parts.
//!
//! Fields are written in a fixed order: integers as fixed-width
//! little-endian, strings and lists prefixed by their length, an optional
//! string by a presence byte. Every input is read in a defined order, so
//! equal inputs give equal bytes.

use std::collections::{BTreeMap, BTreeSet};

use datei_core::config::realisation::PlaceKind;
use rusqlite::{params, Connection};

use super::{tei_files, views, ENGINE_VERSION};
use crate::ir::db::IrDb;
use crate::ir::error::IrError;
use crate::ir::fingerprint_encoder::Encoder;
use crate::ir::search_profile::{
    AttrPredicate, Chars, ChildRole, InnerWhitespace, Role, Rule, RuleKind, SearchProfile, Substitution, Trim,
};
use crate::ir::search_strings::READINGS_CAP;
use crate::ir::view_config::{self, UnitModel};

/// One named part of the fingerprint. The derived order is the parts'
/// order: `engine`, `profile`, `realisations`, `views`, then `view:<id>`
/// and `file:<id>` by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Engine,
    Profile,
    Realisations,
    Views,
    View(i64),
    File(i64),
}

impl Part {
    /// The name stored in `search_index_inputs.part`.
    pub fn name(&self) -> String {
        match self {
            Part::Engine => "engine".into(),
            Part::Profile => "profile".into(),
            Part::Realisations => "realisations".into(),
            Part::Views => "views".into(),
            Part::View(id) => format!("view:{id}"),
            Part::File(id) => format!("file:{id}"),
        }
    }

    /// The part a [`Part::name`] names; `None` for any other string.
    pub fn parse(name: &str) -> Option<Part> {
        match name {
            "engine" => Some(Part::Engine),
            "profile" => Some(Part::Profile),
            "realisations" => Some(Part::Realisations),
            "views" => Some(Part::Views),
            _ => {
                let (kind, id) = name.split_once(':')?;
                let id = id.parse().ok()?;
                match kind {
                    "view" => Some(Part::View(id)),
                    "file" => Some(Part::File(id)),
                    _ => None,
                }
            }
        }
    }
}

/// The fingerprint of the search index's inputs; its parts are described
/// in `docs/src/datei/search-index.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    /// The hex SHA-256 over the parts in order.
    pub overall: String,
    /// The hex SHA-256 per part.
    pub parts: BTreeMap<Part, String>,
}

/// The fingerprint of the search index's inputs
/// (`docs/src/datei/search-index.md`). A bound file the fingerprint
/// covers without a `content_hash` is [`IrError::SearchSourceNotLoaded`].
pub fn fingerprint(conn: &Connection) -> Result<Fingerprint, IrError> {
    let Inputs { parts, not_loaded } = inputs(conn)?;
    if let Some((_, path)) = not_loaded.into_iter().next() {
        return Err(IrError::SearchSourceNotLoaded { path });
    }
    Ok(Fingerprint { overall: overall(&parts), parts })
}

/// The parts that can be taken, and the files the fingerprint covers that
/// have no `content_hash`, as `(id, original_path)` by id; such a file has
/// no part.
pub struct Inputs {
    pub(super) parts: BTreeMap<Part, String>,
    pub(super) not_loaded: Vec<(i64, String)>,
}

/// The overall fingerprint: the part count, then each name and digest.
pub fn overall(parts: &BTreeMap<Part, String>) -> String {
    let mut e = Encoder::new();
    e.list(parts.len());
    for (part, digest) in parts {
        e.str(&part.name());
        e.str(digest);
    }
    e.finish()
}

pub fn inputs(conn: &Connection) -> Result<Inputs, IrError> {
    let mut parts = BTreeMap::new();

    let mut e = Encoder::new();
    e.int(i64::from(ENGINE_VERSION));
    let n = |(a, b, c): (u8, u8, u8)| (u64::from(a), u64::from(b), u64::from(c));
    for (major, minor, patch) in [
        unicode_general_category::UNICODE_VERSION,
        caseless::UNICODE_VERSION,
        n(unicode_normalization::UNICODE_VERSION),
        n(char::UNICODE_VERSION),
    ] {
        for part in [major, minor, patch] {
            e.int(part as i64);
        }
    }
    e.int(READINGS_CAP as i64);
    parts.insert(Part::Engine, e.finish());

    let mut e = Encoder::new();
    // Destructured without `..`, so a new profile field fails to compile
    // here until it is encoded.
    let SearchProfile { version, chars, rule, substitution } = IrDb::get_search_profile_in_conn(conn)?;
    e.int(i64::from(version));
    let Chars { join_hyphens, extra_word_chars, standalone_chars } = chars;
    e.strs(&join_hyphens);
    e.strs(&extra_word_chars);
    e.strs(&standalone_chars);
    e.list(rule.len());
    for Rule {
        element,
        attr,
        ancestor,
        kind,
        trim,
        inner_whitespace,
        qualifier,
        normalized_from,
        children,
    } in &rule
    {
        e.str(element);
        match attr {
            None => e.opt_str(None),
            Some(AttrPredicate { name, equals }) => {
                e.opt_str(Some(name));
                e.opt_str(equals.as_deref());
            }
        }
        e.opt_str(ancestor.as_deref());
        e.str(match kind {
            RuleKind::Join => "join",
            RuleKind::Split => "split",
            RuleKind::Omit => "omit",
            RuleKind::Variants => "variants",
            RuleKind::Optional => "optional",
        });
        e.opt_str(trim.map(|t| match t {
            Trim::Before => "before",
            Trim::After => "after",
            Trim::Both => "both",
        }));
        e.opt_str(inner_whitespace.map(|w| match w {
            InnerWhitespace::Formatting => "formatting",
        }));
        e.opt_str(qualifier.as_deref());
        e.opt_str(normalized_from.as_deref());
        e.list(children.len());
        for ChildRole { element, role } in children {
            e.str(element);
            e.str(match role {
                Role::Reading => "reading",
                Role::Omit => "omit",
            });
        }
    }
    e.list(substitution.len());
    for Substitution { from, to } in &substitution {
        e.str(from);
        e.str(to);
    }
    parts.insert(Part::Profile, e.finish());

    // The declaration the index is built from, stored or default. Names and
    // levels the search does not read (`level`) are left out.
    let declared = IrDb::get_search_realisations_in_conn(conn)?;
    let mut e = Encoder::new();
    e.list(declared.len());
    for r in &declared {
        e.str(r.name().as_str());
        e.list(r.places().len());
        for place in r.places() {
            e.str(place.element().as_str());
            match place.kind() {
                PlaceKind::Value { attribute } => {
                    e.str("value");
                    e.str(attribute.as_str());
                }
                PlaceKind::Pair { forms } => {
                    e.str("pair");
                    e.list(forms.len());
                    for form in forms {
                        e.str(form.as_str());
                    }
                }
                PlaceKind::Optional => e.str("optional"),
            }
        }
        match r.search() {
            None => e.opt_str(None),
            Some(search) => {
                e.opt_str(Some("diplomatic"));
                e.list(search.diplomatic().len());
                for level in search.diplomatic() {
                    e.str(level.as_str());
                }
            }
        }
    }
    parts.insert(Part::Realisations, e.finish());

    let views = views(conn)?;
    let mut e = Encoder::new();
    e.list(views.len());
    for view in &views {
        e.int(view.id.0);
        e.int(i64::from(view.searched.is_some()));
    }
    parts.insert(Part::Views, e.finish());

    let mut searched_files: BTreeSet<i64> = BTreeSet::new();
    for view in &views {
        let Some(units) = view.searched else {
            continue;
        };
        let mut e = Encoder::new();
        e.str(&view.name);
        e.str(match units {
            UnitModel::Chunks => "chunks",
            UnitModel::Whole => "whole",
            UnitModel::DrivenWindows => "driven_windows",
        });
        e.strs(&view_config::resolve_search_segment_elements(conn, view.id)?);
        if units != UnitModel::DrivenWindows {
            e.str(view_config::resolve_chunking(conn, view.id)?.as_sql());
        }

        let files = tei_files(conn, view.id)?;
        e.list(files.len());
        for id in &files {
            e.int(id.0);
        }
        searched_files.extend(files.iter().map(|id| id.0));

        if units == UnitModel::DrivenWindows {
            // A node's windows: each window paired with a node its cells
            // resolve to. Positions and labels are read at query time.
            let cells: Vec<(String, i64)> = conn
                .prepare(
                    "SELECT DISTINCT window_id, node_id FROM driven_cell \
                     WHERE view_id = ?1 AND node_id IS NOT NULL \
                     ORDER BY window_id, node_id",
                )?
                .query_map(params![view.id.0], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            e.list(cells.len());
            for (window_id, node_id) in cells {
                e.str(&window_id);
                e.int(node_id);
            }
        } else {
            let chunks: Vec<(i64, i64, i64)> = conn
                .prepare(
                    "SELECT chunk_idx, root_node_id, doc_order_end FROM route_map \
                     WHERE view_id = ?1 ORDER BY chunk_idx",
                )?
                .query_map(params![view.id.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            e.list(chunks.len());
            for (chunk_idx, root_node_id, doc_order_end) in chunks {
                e.int(chunk_idx);
                e.int(root_node_id);
                e.int(doc_order_end);
            }
        }
        parts.insert(Part::View(view.id.0), e.finish());
    }

    let mut not_loaded = Vec::new();
    let mut file_stmt = conn.prepare("SELECT original_path, content_hash FROM source_files WHERE id = ?1")?;
    for id in searched_files {
        let (path, content_hash): (String, Option<String>) =
            file_stmt.query_row(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let Some(content_hash) = content_hash else {
            not_loaded.push((id, path));
            continue;
        };
        let mut e = Encoder::new();
        e.str(&content_hash);
        parts.insert(Part::File(id), e.finish());
    }
    Ok(Inputs { parts, not_loaded })
}
