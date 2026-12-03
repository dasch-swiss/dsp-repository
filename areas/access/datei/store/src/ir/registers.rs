//! Registers — TEI files that hold a project's entities (persons,
//! places, …), and the entities' local copies in other files.
//!
//! A project declares its registers (`[[project.registers]]`, stored as
//! `project_meta.registers_json`). Pointer resolution
//! ([`super::resolve`]) looks a same-document `#ID` up in the registers
//! when its own file holds no such id. A **local copy** — an element of a
//! declared kind in another file, carrying an entity's `xml:id` — stands
//! for that entity: a pointer resolving to the copy is an occurrence of
//! the register entity. An id held twice, in one register or across
//! registers, identifies no entity. See `docs/architecture/registers.md`.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::error::IrError;
use super::types::NodeId;

/// One declared register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Register {
    /// The register file's `source_files.original_path`, byte-exact.
    pub file: String,
    /// The view that shows the register's entities.
    pub view: String,
    /// The kinds of element that are local copies of its entities in
    /// other files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copies: Vec<CopyKind>,
}

/// A kind of local copy: an element name, optionally only below an
/// ancestor of a given name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyKind {
    pub element: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
}

/// Refuse a declaration the project cannot hold: an empty file, view or
/// copy element, a file declared twice, or a view not in `views`.
pub fn validate(registers: &[Register], views: &[&str]) -> Result<(), IrError> {
    let refuse = |problem: String| IrError::InvalidConfig(format!("registers: {problem}"));
    let mut files = HashSet::new();
    for register in registers {
        if register.file.trim().is_empty() {
            return Err(refuse("a register has no file".into()));
        }
        if !files.insert(register.file.as_str()) {
            return Err(refuse(format!("{:?} is declared twice", register.file)));
        }
        if !views.contains(&register.view.as_str()) {
            return Err(refuse(format!(
                "{:?} names view {:?}, which the project does not have",
                register.file, register.view
            )));
        }
        for copy in &register.copies {
            if copy.element.trim().is_empty() || copy.within.as_ref().is_some_and(|w| w.trim().is_empty()) {
                return Err(refuse(format!("{:?} declares a copy without an element", register.file)));
            }
        }
    }
    Ok(())
}

/// The project's declared registers; none when no row is stored.
pub fn read(conn: &Connection) -> Result<Vec<Register>, IrError> {
    let row: Option<String> = conn
        .query_row("SELECT value FROM project_meta WHERE key = 'registers_json'", [], |r| r.get(0))
        .optional()?;
    Ok(match row {
        Some(json) => serde_json::from_str(&json)?,
        None => Vec::new(),
    })
}

/// How `id` matches the register files `files`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    None,
    /// Exactly one element holds the id.
    One(NodeId),
    /// The id is held more than once: in two registers, or twice in one
    /// (load stores the second as `{id}__dup2`).
    Ambiguous,
}

/// Look `id` up in the register files `files`.
pub fn lookup(conn: &Connection, files: &[i64], id: &str) -> Result<Lookup, IrError> {
    let mut stmt = conn.prepare_cached("SELECT id FROM nodes WHERE source_file_id = ?1 AND xml_id = ?2")?;
    let duplicate = format!("{id}__dup2");
    let mut found = None;
    let mut count = 0;
    for &file in files {
        if let Some(node) = stmt.query_row(params![file, id], |r| r.get::<_, i64>(0)).optional()? {
            found = Some(NodeId(node));
            count += 1;
            if stmt
                .query_row(params![file, duplicate], |r| r.get::<_, i64>(0))
                .optional()?
                .is_some()
            {
                count += 1;
            }
        }
    }
    Ok(match (count, found) {
        (0, _) => Lookup::None,
        (1, Some(node)) => Lookup::One(node),
        _ => Lookup::Ambiguous,
    })
}

/// The project's registers with their registered file ids, read once
/// for a run of lookups.
pub struct Registers {
    declared: Vec<Register>,
    /// Per declared register, its file's id when the file is a registered
    /// TEI file of the project.
    files: Vec<Option<i64>>,
    /// The ids of `files` that are there.
    file_ids: Vec<i64>,
}

impl Registers {
    pub fn load(conn: &Connection) -> Result<Self, IrError> {
        let declared = read(conn)?;
        let mut stmt =
            conn.prepare_cached("SELECT id FROM source_files WHERE original_path = ?1 AND registered = 1")?;
        let mut files = Vec::new();
        for register in &declared {
            files.push(stmt.query_row(params![register.file], |r| r.get::<_, i64>(0)).optional()?);
        }
        let file_ids = files.iter().flatten().copied().collect();
        Ok(Registers { declared, files, file_ids })
    }

    pub fn is_empty(&self) -> bool {
        self.file_ids.is_empty()
    }

    /// The registered register files' ids, in declaration order.
    pub fn file_ids(&self) -> &[i64] {
        &self.file_ids
    }

    /// Each declared register with its file's id, when there.
    pub fn iter(&self) -> impl Iterator<Item = (&Register, Option<i64>)> {
        self.declared.iter().zip(self.files.iter().copied())
    }

    /// The register that holds the file `source_file_id`, if any.
    pub fn of_file(&self, source_file_id: i64) -> Option<&Register> {
        self.iter()
            .find(|&(_, file)| file == Some(source_file_id))
            .map(|(register, _)| register)
    }

    /// The register entity `node` stands for: `node` itself when it is an
    /// element with an `xml:id` in a register file; the register element
    /// with its id when it is a local copy; otherwise none — and none when
    /// the id is ambiguous.
    pub fn entity_of(&self, conn: &Connection, node: NodeId) -> Result<Option<NodeId>, IrError> {
        let Some((file, name, xml_id)) = conn
            .query_row(
                "SELECT source_file_id, element_name, xml_id FROM nodes \
                 WHERE id = ?1 AND xml_id_collision = 0",
                params![node.0],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(None);
        };
        let (Some(name), Some(xml_id)) = (name, xml_id) else {
            return Ok(None);
        };
        let mut stands_for = self.of_file(file).is_some();
        for kind in self.declared.iter().flat_map(|r| &r.copies) {
            if stands_for {
                break;
            }
            stands_for = kind.element == name && within(conn, node, kind.within.as_deref())?;
        }
        if !stands_for {
            return Ok(None);
        }
        Ok(match lookup(conn, &self.file_ids, &xml_id)? {
            Lookup::One(entity) => Some(entity),
            Lookup::None | Lookup::Ambiguous => None,
        })
    }
}

/// Whether `node` lies below an element named `ancestor`; always for no
/// ancestor.
pub(crate) fn within(conn: &Connection, node: NodeId, ancestor: Option<&str>) -> Result<bool, IrError> {
    let Some(ancestor) = ancestor else {
        return Ok(true);
    };
    Ok(conn
        .query_row(
            "WITH RECURSIVE up(id, parent_id, element_name) AS ( \
               SELECT id, parent_id, element_name FROM nodes WHERE id = ?1 \
               UNION ALL \
               SELECT n.id, n.parent_id, n.element_name FROM nodes n JOIN up ON n.id = up.parent_id) \
             SELECT 1 FROM up WHERE id != ?1 AND element_name = ?2 LIMIT 1",
            params![node.0, ancestor],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The occurrences of each of `entities`: the source elements of every
/// resolved pointer whose target is the entity or a local copy of it, in
/// file and document order. An entity without one is absent.
pub fn occurrences_of(
    conn: &Connection,
    registers: &Registers,
    entities: &[NodeId],
) -> Result<HashMap<NodeId, Vec<NodeId>>, IrError> {
    let ids = serde_json::to_string(&entities.iter().map(|e| e.0).collect::<Vec<_>>())?;
    // Every element carrying an entity's id: the entity and its candidate
    // copies; a candidate counts when it stands for its entity.
    let mut stmt = conn.prepare_cached(
        "SELECT e.id, c.id FROM json_each(?1) j \
         JOIN nodes e ON e.id = j.value \
         JOIN nodes c ON c.xml_id = e.xml_id",
    )?;
    let candidates = stmt
        .query_map(params![ids], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut target_of: HashMap<i64, NodeId> = HashMap::new();
    for (entity, candidate) in candidates {
        if registers.entity_of(conn, NodeId(candidate))? == Some(NodeId(entity)) {
            target_of.insert(candidate, NodeId(entity));
        }
    }
    let targets = serde_json::to_string(&target_of.keys().collect::<Vec<_>>())?;
    let mut edges = conn.prepare_cached(
        "SELECT e.target_node_id, n.source_file_id, n.doc_order, n.id \
         FROM json_each(?1) j \
         JOIN ref_edges e ON e.target_node_id = j.value \
         JOIN nodes n ON n.id = e.source_node_id",
    )?;
    let mut sources: HashMap<NodeId, Vec<(i64, i64, i64)>> = HashMap::new();
    for row in edges.query_map(params![targets], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })? {
        let (target, file, doc_order, source) = row?;
        sources.entry(target_of[&target]).or_default().push((file, doc_order, source));
    }
    Ok(sources
        .into_iter()
        .map(|(entity, mut found)| {
            found.sort_unstable();
            found.dedup();
            (entity, found.into_iter().map(|(_, _, id)| NodeId(id)).collect())
        })
        .collect())
}

/// What the declared registers resolve, for the operator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RegisterReport {
    pub registers: Vec<RegisterLine>,
    /// Pointers left unresolved because their id is ambiguous.
    pub ambiguous_pointers: u64,
}

/// One register's line of the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterLine {
    pub file: String,
    /// The file is not a registered TEI file of the project.
    pub missing: bool,
    /// Elements of the file that carry an `xml:id`.
    pub entities: u64,
    /// Local copies, in other files, that stand for one of the
    /// project's register entities.
    pub copies_matched: u64,
    /// Local copies whose id no register holds.
    pub copies_unmatched: u64,
    /// Local copies whose id is ambiguous.
    pub copies_ambiguous: u64,
}

/// The report over the project's declared registers.
pub fn report(conn: &Connection) -> Result<RegisterReport, IrError> {
    let registers = Registers::load(conn)?;
    let files = registers.file_ids();
    let mut lines = Vec::new();
    for (register, file) in registers.iter() {
        let entities: u64 = match file {
            Some(file) => conn.query_row(
                "SELECT COUNT(*) FROM nodes WHERE source_file_id = ?1 AND xml_id IS NOT NULL",
                params![file],
                |r| r.get::<_, i64>(0).map(|n| n as u64),
            )?,
            None => 0,
        };
        let mut line = RegisterLine {
            file: register.file.clone(),
            missing: file.is_none(),
            entities,
            copies_matched: 0,
            copies_unmatched: 0,
            copies_ambiguous: 0,
        };
        for kind in &register.copies {
            let mut stmt = conn.prepare_cached(
                "SELECT id, source_file_id, xml_id FROM nodes \
                 WHERE element_name = ?1 AND xml_id IS NOT NULL AND xml_id_collision = 0",
            )?;
            let copies = stmt
                .query_map(params![kind.element], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (node, copy_file, xml_id) in copies {
                if files.contains(&copy_file) || !within(conn, NodeId(node), kind.within.as_deref())? {
                    continue;
                }
                match lookup(conn, files, &xml_id)? {
                    Lookup::One(_) => line.copies_matched += 1,
                    Lookup::None => line.copies_unmatched += 1,
                    Lookup::Ambiguous => line.copies_ambiguous += 1,
                }
            }
        }
        lines.push(line);
    }
    let ambiguous_pointers: u64 = conn.query_row(
        "SELECT COUNT(*) FROM ref_edges WHERE unresolved_reason = 'ambiguous_register'",
        [],
        |r| r.get::<_, i64>(0).map(|n| n as u64),
    )?;
    Ok(RegisterReport { registers: lines, ambiguous_pointers })
}
