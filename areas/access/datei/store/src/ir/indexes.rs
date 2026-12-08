//! Index pages — a project's declared listings of a register's entities,
//! ordered by label under a collation (`[[project.indexes]]`, stored as
//! `project_meta.indexes_json`).
//!
//! [`load`] reads one index once: its entities, their labels, their order
//! under the index's collation, their initial groups and the folded tokens
//! a typed name is matched against. See `docs/src/datei/indexes.md`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use icu_collator::options::{CollatorOptions, Strength};
use icu_collator::{Collator, CollatorBorrowed};
use icu_locale_core::Locale;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::cross_view::{unit_positions_for_nodes, NodeTarget};
use super::error::IrError;
use super::registers::{self, Register};
use super::search_profile::{valid_name, AttrPredicate, SearchProfile};
use super::search_result_sets::{valid_id, EntityCondition};
use super::search_strings::{tokenize, CharClasses, Flat, Substitutions, Target};
use super::types::{NodeId, SourceFileId, ViewId};
use super::view_config::{resolve_unit_model, UnitModel};

/// One declared index page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "IndexWire", into = "IndexWire")]
pub struct Index {
    /// `[a-z0-9-]+`, unique in the project.
    pub id: String,
    /// Shown to readers; not blank, unique in the project.
    pub name: String,
    /// The URL segment: a view slug, unique in the project.
    pub slug: String,
    /// The `file` of a declared register.
    pub register: String,
    /// Which elements of the register file are entities; its `label` is
    /// unused. An entity also carries an `xml:id`.
    pub entity: EntityCondition,
    pub label: LabelSpec,
    /// A BCP 47 locale naming the collation.
    pub collation: String,
    /// Entities per page; at least 1.
    pub page_size: u32,
    /// The page offers the initial-letter filter.
    pub initials: bool,
}

/// An entity's label: the text of its parts, the empty ones left out,
/// joined by the separator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelSpec {
    pub parts: Vec<LabelPart>,
    #[serde(default)]
    pub separator: String,
}

/// One part of a label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelPart {
    /// The value of this attribute on the entity.
    Attribute(String),
    /// The text of the element this path of child names leads to, each
    /// step the first child of that name (`persName/surname`).
    Child(String),
}

/// An index as stored: the entity condition as its own table.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexWire {
    id: String,
    name: String,
    slug: String,
    register: String,
    entity: EntityWire,
    label: LabelSpec,
    collation: String,
    page_size: u32,
    initials: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntityWire {
    element: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attr: Option<AttrPredicate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ancestor: Option<String>,
}

impl TryFrom<IndexWire> for Index {
    type Error = String;

    fn try_from(wire: IndexWire) -> Result<Self, String> {
        let entity = EntityCondition {
            element: wire.entity.element,
            attr: wire.entity.attr,
            ancestor: wire.entity.ancestor,
            ancestor_attr: None,
            label: None,
        }
        .validated()
        .map_err(|p| format!("index {:?}: entity: {p}", wire.id))?;
        Ok(Index {
            id: wire.id,
            name: wire.name,
            slug: wire.slug,
            register: wire.register,
            entity,
            label: wire.label,
            collation: wire.collation,
            page_size: wire.page_size,
            initials: wire.initials,
        })
    }
}

impl From<Index> for IndexWire {
    fn from(index: Index) -> Self {
        IndexWire {
            id: index.id,
            name: index.name,
            slug: index.slug,
            register: index.register,
            entity: EntityWire {
                element: index.entity.element,
                attr: index.entity.attr,
                ancestor: index.entity.ancestor,
            },
            label: index.label,
            collation: index.collation,
            page_size: index.page_size,
            initials: index.initials,
        }
    }
}

/// Refuse a declaration the project cannot hold: an id, name or slug that
/// is malformed or used twice, a register not among `registers`, a label
/// without parts or with a malformed name, a collation that is no locale,
/// or a page size of 0. A well-formed locale without its own collation
/// gets the root order.
pub fn validate(indexes: &[Index], registers: &[Register]) -> Result<(), IrError> {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut slugs = HashSet::new();
    for index in indexes {
        let refuse = |problem: String| IrError::InvalidConfig(format!("indexes: index {:?}: {problem}", index.id));
        if !valid_id(&index.id) {
            return Err(refuse("the id must match [a-z0-9-]+".into()));
        }
        if !ids.insert(index.id.as_str()) {
            return Err(refuse("the id is used twice".into()));
        }
        let name = index.name.trim();
        if name.is_empty() {
            return Err(refuse("the name is blank".into()));
        }
        if !names.insert(name) {
            return Err(refuse(format!("the name {name:?} is used twice")));
        }
        if !super::db::is_valid_view_slug(&index.slug) {
            return Err(refuse(format!("the slug {:?} is no slug", index.slug)));
        }
        if !slugs.insert(index.slug.as_str()) {
            return Err(refuse(format!("the slug {:?} is used twice", index.slug)));
        }
        if !registers.iter().any(|r| r.file == index.register) {
            return Err(refuse(format!("{:?} is not a declared register", index.register)));
        }
        if index.label.parts.is_empty() {
            return Err(refuse("the label has no part".into()));
        }
        for part in &index.label.parts {
            let malformed = match part {
                LabelPart::Attribute(name) => !valid_name(name),
                LabelPart::Child(path) => !path.split('/').all(valid_name),
            };
            if malformed {
                return Err(refuse(format!("the label part {part:?} is malformed")));
            }
        }
        if index.collation.parse::<Locale>().is_err() {
            return Err(refuse(format!("the collation {:?} is no locale", index.collation)));
        }
        if index.page_size == 0 {
            return Err(refuse("the page size is 0".into()));
        }
    }
    Ok(())
}

/// The project's declared indexes; none when no row is stored.
pub fn read(conn: &Connection) -> Result<Vec<Index>, IrError> {
    let row: Option<String> = conn
        .query_row("SELECT value FROM project_meta WHERE key = 'indexes_json'", [], |r| r.get(0))
        .optional()?;
    Ok(match row {
        Some(json) => serde_json::from_str(&json)?,
        None => Vec::new(),
    })
}

/// One entity of a loaded index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntity {
    pub node: NodeId,
    pub xml_id: String,
    pub label: Option<String>,
    /// The position of its initial group in [`LoadedIndex::groups`]; `None`
    /// for an unlabelled entity.
    pub group: Option<usize>,
    /// Its label's tokens, folded as a typed name is ([`NameFolder`]).
    pub tokens: Vec<String>,
}

/// An initial group of a loaded index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Initial {
    /// The labels that start with no letter.
    NonLetter,
    /// The labels that start with a letter equal to this one at primary
    /// strength: the least of their first characters under the collation,
    /// uppercased (`A` for `Äbli`, `Adam`, `adler` under `de`).
    Letter(String),
}

/// An index with its entities read and ordered.
#[derive(Debug, Clone)]
pub struct LoadedIndex {
    pub index: Index,
    /// Labelled entities under the collation, ties in document order, then
    /// the unlabelled ones in document order.
    pub entities: Vec<IndexEntity>,
    /// In the order of their entities; the non-letter group first.
    pub groups: Vec<Initial>,
}

impl LoadedIndex {
    /// The entities in `group` (all for `None`) whose tokens hold a token
    /// starting with each of `name`'s tokens (all for none), in order.
    pub fn narrowed(&self, group: Option<usize>, name: &[String]) -> Vec<&IndexEntity> {
        self.entities
            .iter()
            .filter(|e| group.is_none() || e.group == group)
            .filter(|e| prefixes_all(name, &e.tokens))
            .collect()
    }
}

/// Whether every word prefixes some token: the rule by which a typed term
/// keeps an item of a list, both folded by a [`NameFolder`]. No words keep
/// every item.
pub fn prefixes_all(words: &[String], tokens: &[String]) -> bool {
    words.iter().all(|w| tokens.iter().any(|t| t.starts_with(w.as_str())))
}

/// A typed term as the words that narrow a list ([`prefixes_all`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Narrowing {
    words: Vec<String>,
}

impl Narrowing {
    /// `term` folded by `folder`.
    pub fn new(folder: &NameFolder, term: &str) -> Self {
        Narrowing { words: folder.fold(term) }
    }

    /// Whether the term folds to no words, and so keeps every item.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Whether the item folded to `tokens` is kept.
    pub fn keeps(&self, tokens: &[String]) -> bool {
        prefixes_all(&self.words, tokens)
    }
}

/// Folds a label or a typed name into tokens as the search profile folds a
/// query: its token characters, case folded, marks stripped, substitutions
/// applied.
pub struct NameFolder {
    classes: CharClasses,
    substitutions: Substitutions,
}

impl NameFolder {
    pub fn new(profile: &SearchProfile) -> Self {
        NameFolder {
            classes: CharClasses::new(&profile.chars),
            substitutions: Substitutions::new(&profile.substitution),
        }
    }

    pub fn fold(&self, text: &str) -> Vec<String> {
        let input = [Flat::Text {
            node: NodeId(0),
            doc_order: 0,
            text,
            char_offset: 0,
            ancestor_set_id: 0,
            target: Target::Both,
        }];
        tokenize(&self.classes, &input, &self.substitutions)
            .into_iter()
            .map(|t| t.normalized)
            .collect()
    }
}

/// Read `index`: its entities in the register file `file` (the
/// register's registered file id), labelled, ordered and grouped.
pub fn load(
    conn: &Connection,
    index: &Index,
    file: i64,
    profile: &SearchProfile,
    folder: &NameFolder,
) -> Result<LoadedIndex, IrError> {
    let locale: Locale = index.collation.parse().map_err(|_| {
        IrError::InvalidConfig(format!(
            "indexes: index {:?}: the collation {:?} is no locale",
            index.id, index.collation
        ))
    })?;
    let tertiary = collator(&index.id, &locale, None)?;
    let primary = collator(&index.id, &locale, Some(Strength::Primary))?;

    let mut entities = Vec::new();
    for (node, xml_id, doc_order) in entity_rows(conn, &index.entity, file)? {
        let label = label(conn, profile, file, node, &index.label)?;
        let tokens = label.as_deref().map(|l| folder.fold(l)).unwrap_or_default();
        entities.push((doc_order, IndexEntity { node, xml_id, label, group: None, tokens }));
    }
    entities.sort_by(|(a_order, a), (b_order, b)| {
        let by_label = match (&a.label, &b.label) {
            (Some(a), Some(b)) => tertiary.compare(a, b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        by_label.then(a_order.cmp(b_order))
    });
    let mut entities: Vec<IndexEntity> = entities.into_iter().map(|(_, e)| e).collect();
    let groups = group(&mut entities, &primary, &tertiary);
    Ok(LoadedIndex { index: index.clone(), entities, groups })
}

fn collator(id: &str, locale: &Locale, strength: Option<Strength>) -> Result<CollatorBorrowed<'static>, IrError> {
    let mut options = CollatorOptions::default();
    options.strength = strength;
    Collator::try_new(locale.into(), options)
        .map_err(|e| IrError::InvalidConfig(format!("indexes: index {id:?}: no collation: {e}")))
}

/// Assign each labelled entity of the ordered `entities` its initial group
/// and return the groups: the non-letter group first, then a letter group
/// for each run of first characters equal under `primary`, shown by the
/// least of them under `tertiary`.
fn group(
    entities: &mut [IndexEntity],
    primary: &CollatorBorrowed<'static>,
    tertiary: &CollatorBorrowed<'static>,
) -> Vec<Initial> {
    let first = |e: &IndexEntity| e.label.as_deref().and_then(|l| l.chars().next());
    let mut groups = Vec::new();
    if entities.iter().filter_map(first).any(|c| !c.is_alphabetic()) {
        groups.push(Initial::NonLetter);
    }
    let non_letter = groups.first().map(|_| 0);
    let compare = |collator: &CollatorBorrowed<'static>, a: char, b: char| {
        collator.compare(a.encode_utf8(&mut [0; 4]), b.encode_utf8(&mut [0; 4]))
    };
    // The current letter group's first character and least character.
    let mut current: Option<(char, char)> = None;
    for entity in entities.iter_mut() {
        let Some(c) = first(entity) else {
            continue;
        };
        if !c.is_alphabetic() {
            entity.group = non_letter;
            continue;
        }
        match &mut current {
            Some((g, least)) if compare(primary, *g, c) == Ordering::Equal => {
                if compare(tertiary, c, *least) == Ordering::Less {
                    *least = c;
                    *groups.last_mut().expect("the current group") = Initial::Letter(c.to_uppercase().collect());
                }
            }
            _ => {
                current = Some((c, c));
                groups.push(Initial::Letter(c.to_uppercase().collect()));
            }
        }
        entity.group = Some(groups.len() - 1);
    }
    groups
}

/// The register file's elements satisfying `condition` with an `xml:id`
/// that identifies them, in document order: node, `xml:id`, `doc_order`.
/// An id held more than once in the file, by any element, identifies no
/// entity, as for pointer resolution ([`registers::lookup`]).
fn entity_rows(
    conn: &Connection,
    condition: &EntityCondition,
    file: i64,
) -> Result<Vec<(NodeId, String, i64)>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, xml_id, xml_id_collision, doc_order FROM nodes \
         INDEXED BY idx_nodes_source_element_doc_order \
         WHERE source_file_id = ?1 AND element_name = ?2 AND xml_id IS NOT NULL \
         ORDER BY doc_order",
    )?;
    let rows = stmt
        .query_map(params![file, condition.element], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    // A repeated id is stored `{id}__dup{n}`, marked collided.
    let held_twice: HashSet<String> = conn
        .prepare(
            "SELECT xml_id FROM nodes \
             WHERE source_file_id = ?1 AND xml_id IS NOT NULL AND xml_id_collision != 0",
        )?
        .query_map(params![file], |r| r.get::<_, String>(0))?
        .filter_map(|id| {
            id.map(|id| id.rsplit_once("__dup").map(|(base, _)| base.to_string()))
                .transpose()
        })
        .collect::<Result<_, _>>()?;
    let mut attribute = conn.prepare_cached("SELECT value FROM attributes WHERE node_id = ?1 AND name = ?2")?;
    let mut out = Vec::new();
    for (node, xml_id, collided, doc_order) in rows {
        if collided || held_twice.contains(&xml_id) {
            continue;
        }
        if let Some(predicate) = &condition.attr {
            let value: Option<String> = if predicate.name == "xml:id" {
                Some(xml_id.clone())
            } else {
                attribute.query_row(params![node, predicate.name], |r| r.get(0)).optional()?
            };
            let holds = match (&value, &predicate.equals) {
                (None, _) => false,
                (Some(_), None) => true,
                (Some(v), Some(equals)) => v == equals,
            };
            if !holds {
                continue;
            }
        }
        if !registers::within(conn, NodeId(node), condition.ancestor.as_deref())? {
            continue;
        }
        out.push((NodeId(node), xml_id, doc_order));
    }
    Ok(out)
}

/// The label of `entity`: the text of each part, the empty ones left out,
/// joined by the separator; `None` when every part is empty.
fn label(
    conn: &Connection,
    profile: &SearchProfile,
    file: i64,
    entity: NodeId,
    spec: &LabelSpec,
) -> Result<Option<String>, IrError> {
    let mut texts = Vec::new();
    for part in &spec.parts {
        let text = match part {
            LabelPart::Attribute(name) if name == "xml:id" => conn
                .query_row("SELECT xml_id FROM nodes WHERE id = ?1", params![entity.0], |r| {
                    r.get::<_, Option<String>>(0)
                })?
                .unwrap_or_default(),
            LabelPart::Attribute(name) => conn
                .query_row(
                    "SELECT value FROM attributes WHERE node_id = ?1 AND name = ?2",
                    params![entity.0, name],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_default(),
            LabelPart::Child(path) => match descend(conn, file, entity, path)? {
                Some((start, end)) => super::search_query::element_label_text(conn, profile, file, start, end)?,
                None => String::new(),
            },
        };
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            texts.push(text);
        }
    }
    Ok((!texts.is_empty()).then(|| texts.join(&spec.separator)))
}

/// The `doc_order` range of the element `path` leads to from `node`, each
/// step the first child of that name.
fn descend(conn: &Connection, file: i64, node: NodeId, path: &str) -> Result<Option<(i64, i64)>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, doc_order, subtree_end FROM nodes \
         INDEXED BY idx_nodes_source_element_doc_order \
         WHERE source_file_id = ?1 AND element_name = ?2 AND doc_order > ?3 \
           AND doc_order <= ?4 AND parent_id = ?5 \
         ORDER BY doc_order LIMIT 1",
    )?;
    let (mut start, mut end): (i64, i64) =
        conn.query_row("SELECT doc_order, subtree_end FROM nodes WHERE id = ?1", params![node.0], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let mut parent = node.0;
    for name in path.split('/') {
        let Some((id, s, e)) = stmt
            .query_row(params![file, name, start, end, parent], |r| {
                Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?
        else {
            return Ok(None);
        };
        (parent, start, end) = (id, s, e);
    }
    Ok(Some((start, end)))
}

/// A view occurrences are placed in, with its units' labels in display
/// order, read once ([`place_views`]).
#[derive(Debug, Clone)]
pub struct PlaceView {
    pub slug: String,
    pub id: ViewId,
    labels: Vec<String>,
}

/// `views` (slug and id, in order) as occurrences are placed in them; a
/// `file_driven` view is left out — its units are windows, which no node
/// addresses.
pub fn place_views(conn: &Connection, views: &[(String, ViewId)]) -> Result<Vec<PlaceView>, IrError> {
    let mut out = Vec::new();
    for (slug, id) in views {
        let labels = match resolve_unit_model(conn, *id)? {
            UnitModel::Chunks => super::chunk_labels::ordered_labels(conn, *id)?,
            UnitModel::Whole => super::db::list_views_with_slug_and_label_in_conn(conn)?
                .into_iter()
                .filter(|(view, _, _)| view == id)
                .map(|(_, _, label)| label)
                .collect(),
            UnitModel::DrivenWindows => continue,
        };
        out.push(PlaceView { slug: slug.clone(), id: *id, labels });
    }
    Ok(out)
}

/// One occurrence placed in a unit of a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// The view's slug.
    pub view: String,
    pub unit_label: String,
    /// The occurrence's durable id, which a link lands on (`?at=`).
    pub durable_id: String,
}

/// Each entity's `occurrences` placed in the units of `views`: by view (in
/// the order given), then unit position, then document order, one entry
/// per occurrence and view holding it. An occurrence without a durable
/// id, or in no unit of a view, is left out.
pub fn place(
    conn: &Connection,
    occurrences: &HashMap<NodeId, Vec<NodeId>>,
    views: &[PlaceView],
) -> Result<HashMap<NodeId, Vec<Placed>>, IrError> {
    let nodes: Vec<i64> = occurrences.values().flatten().map(|n| n.0).collect();
    let mut stmt = conn.prepare_cached(
        "SELECT n.id, n.source_file_id, n.doc_order, n.subtree_end, n.durable_id \
         FROM json_each(?1) j JOIN nodes n ON n.id = j.value",
    )?;
    let mut targets = Vec::new();
    let mut durable: HashMap<NodeId, String> = HashMap::new();
    for row in stmt.query_map(params![serde_json::to_string(&nodes)?], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })? {
        let (node, file, doc_order, subtree_end, durable_id) = row?;
        let Some(durable_id) = durable_id else {
            continue;
        };
        durable.insert(NodeId(node), durable_id);
        targets.push(NodeTarget {
            node_id: NodeId(node),
            source_file_id: SourceFileId(file),
            doc_order,
            subtree_end,
        });
    }
    let target_of: HashMap<NodeId, &NodeTarget> = targets.iter().map(|t| (t.node_id, t)).collect();
    // Per view, in order: each placed node's position.
    let mut placed_in = Vec::new();
    for view in views {
        placed_in.push((view, unit_positions_for_nodes(conn, view.id, &targets)?));
    }
    let mut out = HashMap::new();
    for (entity, nodes) in occurrences {
        // (view order, position, file, doc_order, placed)
        let mut placed: Vec<(usize, usize, i64, i64, Placed)> = Vec::new();
        for (order, (view, positions)) in placed_in.iter().enumerate() {
            for node in nodes {
                let (Some(&position), Some(target)) = (positions.get(node), target_of.get(node)) else {
                    continue;
                };
                placed.push((
                    order,
                    position,
                    target.source_file_id.0,
                    target.doc_order,
                    Placed {
                        view: view.slug.clone(),
                        unit_label: view.labels.get(position).cloned().unwrap_or_default(),
                        durable_id: durable[node].clone(),
                    },
                ));
            }
        }
        if placed.is_empty() {
            continue;
        }
        placed.sort_by_key(|&(order, position, file, doc_order, _)| (order, position, file, doc_order));
        out.insert(*entity, placed.into_iter().map(|p| p.4).collect());
    }
    Ok(out)
}
