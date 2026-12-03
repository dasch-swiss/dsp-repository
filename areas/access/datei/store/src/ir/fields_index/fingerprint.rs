//! The fingerprint of the field values: a SHA-256 over every input they
//! are built from, in the canonical encoding of
//! [`crate::ir::fingerprint_encoder`], taken in named parts.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection};

use super::{field_views, ENGINE_VERSION};
use crate::ir::error::IrError;
use crate::ir::fields::{FieldDef, FieldType, FieldValue};
use crate::ir::fingerprint_encoder::Encoder;
use crate::ir::search_index::tei_files;
use crate::ir::view_config::{self, UnitModel};

/// One named part of the fingerprint. The derived order is the parts'
/// order: `engine`, then `fields:<id>`, `units:<id>`,
/// `labels:<id>`, `orders:<id>` and `file:<id>` by view or file id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Engine,
    Fields(i64),
    Units(i64),
    Labels(i64),
    Orders(i64),
    File(i64),
}

impl Part {
    /// The name stored in `field_inputs.part`.
    pub fn name(&self) -> String {
        match self {
            Part::Engine => "engine".into(),
            Part::Fields(id) => format!("fields:{id}"),
            Part::Units(id) => format!("units:{id}"),
            Part::Labels(id) => format!("labels:{id}"),
            Part::Orders(id) => format!("orders:{id}"),
            Part::File(id) => format!("file:{id}"),
        }
    }

    /// The part a [`Part::name`] names; `None` for any other string.
    pub fn parse(name: &str) -> Option<Part> {
        match name {
            "engine" => Some(Part::Engine),
            _ => {
                let (kind, id) = name.split_once(':')?;
                let id = id.parse().ok()?;
                match kind {
                    "fields" => Some(Part::Fields(id)),
                    "units" => Some(Part::Units(id)),
                    "labels" => Some(Part::Labels(id)),
                    "orders" => Some(Part::Orders(id)),
                    "file" => Some(Part::File(id)),
                    _ => None,
                }
            }
        }
    }
}

/// The fingerprint of the field values' inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    /// The hex SHA-256 over the parts in order.
    pub overall: String,
    /// The hex SHA-256 per part.
    pub parts: BTreeMap<Part, String>,
}

/// The fingerprint of the field values' inputs. A bound file the
/// fingerprint covers without a `content_hash` is
/// [`IrError::FieldsSourceNotLoaded`].
pub fn fingerprint(conn: &Connection) -> Result<Fingerprint, IrError> {
    let Inputs { parts, not_loaded } = inputs(conn)?;
    if let Some((_, path)) = not_loaded.into_iter().next() {
        return Err(IrError::FieldsSourceNotLoaded { path });
    }
    Ok(Fingerprint { overall: overall(&parts), parts })
}

/// The parts that can be taken, and the files the fingerprint covers that
/// have no `content_hash`, as `(id, original_path)` by id; such a file has
/// no part.
pub(super) struct Inputs {
    pub(super) parts: BTreeMap<Part, String>,
    pub(super) not_loaded: Vec<(i64, String)>,
}

/// The overall fingerprint: the part count, then each name and digest.
pub(super) fn overall(parts: &BTreeMap<Part, String>) -> String {
    let mut e = Encoder::new();
    e.list(parts.len());
    for (part, digest) in parts {
        e.str(&part.name());
        e.str(digest);
    }
    e.finish()
}

/// What a field's values are read from: everything of the definition but
/// its name, flags and collation, which the finder reads at request time.
fn encode_extraction(e: &mut Encoder, field: &FieldDef) {
    e.str(&field.id);
    e.str(match field.field_type {
        FieldType::Text => "text",
        FieldType::Date => "date",
        FieldType::Number => "number",
    });
    let condition = &field.condition;
    e.str(&condition.element);
    for predicate in [&condition.attr, &condition.ancestor_attr] {
        match predicate {
            None => e.opt_str(None),
            Some(p) => {
                e.opt_str(Some(&p.name));
                e.opt_str(p.equals.as_deref());
            }
        }
    }
    e.opt_str(condition.ancestor.as_deref());
    match &field.value {
        FieldValue::Attribute(name) => {
            e.str("attribute");
            e.str(name);
        }
        FieldValue::Attributes(names) => {
            e.str("attributes");
            e.int(names.len() as i64);
            for name in names {
                e.str(name);
            }
        }
        FieldValue::Text => e.str("text"),
    }
    e.opt_str(field.regex.as_deref());
}

pub(super) fn inputs(conn: &Connection) -> Result<Inputs, IrError> {
    let mut parts = BTreeMap::new();

    let mut e = Encoder::new();
    e.int(i64::from(ENGINE_VERSION));
    parts.insert(Part::Engine, e.finish());

    let mut bound_files: BTreeSet<i64> = BTreeSet::new();
    for view in field_views(conn)? {
        let id = view.id.0;

        let mut fields: Vec<&FieldDef> = view.fields.iter().collect();
        fields.sort_by(|a, b| a.id.cmp(&b.id));
        let mut e = Encoder::new();
        e.list(fields.len());
        for field in fields {
            encode_extraction(&mut e, field);
        }
        // The rules are read as the build reads them, so a stored list that
        // fails validation fails here too.
        view_config::resolve_whitespace_rules(conn, view.id)?;
        let rules = view_config::get_whitespace_rules(conn, view.id)?;
        e.str(&serde_json::to_string(&rules)?);
        parts.insert(Part::Fields(id), e.finish());

        let mut e = Encoder::new();
        e.str(match view_config::resolve_unit_model(conn, view.id)? {
            UnitModel::Chunks => "chunks",
            UnitModel::Whole => "whole",
            UnitModel::DrivenWindows => "driven_windows",
        });
        let chunks: Vec<(i64, i64, i64)> = conn
            .prepare(
                "SELECT chunk_idx, root_node_id, doc_order_end FROM route_map \
                 WHERE view_id = ?1 ORDER BY chunk_idx",
            )?
            .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        e.list(chunks.len());
        for (chunk_idx, root_node_id, doc_order_end) in chunks {
            e.int(chunk_idx);
            e.int(root_node_id);
            e.int(doc_order_end);
        }
        let files = tei_files(conn, view.id)?;
        e.list(files.len());
        for file in &files {
            e.int(file.0);
        }
        bound_files.extend(files.iter().map(|f| f.0));
        parts.insert(Part::Units(id), e.finish());

        let labels: Vec<(i64, String)> = conn
            .prepare(
                "SELECT root_node_id, label FROM chunk_labels \
                 WHERE view_id = ?1 ORDER BY root_node_id",
            )?
            .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut e = Encoder::new();
        e.list(labels.len());
        for (root_node_id, label) in labels {
            e.int(root_node_id);
            e.str(&label);
        }
        parts.insert(Part::Labels(id), e.finish());

        let orders: Vec<(i64, i64)> = conn
            .prepare(
                "SELECT root_node_id, order_index FROM chunk_orders \
                 WHERE view_id = ?1 ORDER BY root_node_id",
            )?
            .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut e = Encoder::new();
        e.list(orders.len());
        for (root_node_id, order_index) in orders {
            e.int(root_node_id);
            e.int(order_index);
        }
        parts.insert(Part::Orders(id), e.finish());
    }

    let mut not_loaded = Vec::new();
    let mut file_stmt = conn.prepare("SELECT original_path, content_hash FROM source_files WHERE id = ?1")?;
    for id in bound_files {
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
