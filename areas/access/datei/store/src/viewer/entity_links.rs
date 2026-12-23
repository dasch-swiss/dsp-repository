//! Entity links: an element a view names in `links.entities` renders its
//! content as a link to the register entity its pointer resolves to.
//!
//! The element links when its resolved pointers give exactly one register
//! entity ([`crate::ir::registers::Registers::entity_of`]), that entity's
//! register view holds it in a unit
//! ([`crate::ir::cross_view::unit_positions_with_extents`]) and the surface
//! links into that view. The href lands on the entity:
//! `{base}?at={durable id}#{durable id}`. The base is the surface's — the
//! presenter and the preview address a view differently —
//! so the caller passes [`EntityLinks`] with the request. In a
//! `file_driven` view the landing is the lowest window holding the entity:
//! `?at=` names one place.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::ir::cross_view::{unit_positions_with_extents, NodeTarget, UnitExtents};
use crate::ir::db::find_view_id_by_name_in_conn;
use crate::ir::query::{name_placeholders, IN_CLAUSE_CHUNK};
use crate::ir::registers::Registers;
use crate::ir::types::RenderEvent;
use crate::ir::view_config::resolve_entity_link_elements;
use crate::ir::{IrError, NodeId, SourceFileId, ViewId};
use crate::processing::dom_generator_ir::{ElementLink, ElementLinkMap, EntityLink};

/// How the requesting surface links into a view; the default renders no
/// entity links.
#[derive(Debug, Clone, Default)]
pub struct EntityLinks {
    surface: Option<Surface>,
    unit_route: Option<String>,
}

#[derive(Debug, Clone)]
enum Surface {
    /// `{project root}/{view slug}`, into the published views only.
    Presenter { project_root: String, published: HashSet<String> },
    /// `/{project}/view/{view id}/preview`, into every view.
    Preview { project: String },
}

impl EntityLinks {
    /// Links as the presenter addresses a view; `published` names the
    /// views it serves. `project_root` is the project's encoded absolute
    /// path with no trailing slash (`/0002`); it is prefixed to each link
    /// as given and never encoded again.
    pub fn presenter(project_root: &str, published: HashSet<String>) -> Self {
        EntityLinks {
            surface: Some(Surface::Presenter { project_root: project_root.to_string(), published }),
            unit_route: None,
        }
    }

    /// Whether the page is the presenter's, which serves an immutable
    /// published snapshot: its navigation tables may read the rows
    /// prepared at rebuild. The preview's data changes under
    /// edits, so it never does.
    pub fn reads_prepared_navigation(&self) -> bool {
        matches!(self.surface, Some(Surface::Presenter { .. }))
    }

    /// Links as the preview addresses a view.
    pub fn preview(project: &str) -> Self {
        EntityLinks {
            surface: Some(Surface::Preview { project: project.to_string() }),
            unit_route: None,
        }
    }

    /// These links on the reading screen of a unit whose reading route,
    /// with its carried query and ending in `?` or `&`, is `route`: a
    /// trigger links to it with its image and viewer
    /// ([`crate::ir::nav_prepared::fill_unit_route`]).
    pub fn on_unit_route(self, route: String) -> Self {
        EntityLinks { unit_route: Some(route), ..self }
    }

    /// The reading route a trigger links to; `None` on a surface without
    /// one, where a trigger links its image.
    pub fn unit_route(&self) -> Option<&str> {
        self.unit_route.as_deref()
    }
}

/// How one page links into views: the surface, the painted view and the
/// reading state a link into the painted view carries.
#[derive(Debug)]
pub struct LinkSurface {
    surface: Surface,
    pub view_id: ViewId,
    carried_suffix: String,
}

impl LinkSurface {
    /// `None` when `links` addresses no surface.
    pub fn new(links: &EntityLinks, view_id: ViewId, carried_suffix: &str) -> Option<Self> {
        Some(LinkSurface {
            surface: links.surface.clone()?,
            view_id,
            carried_suffix: carried_suffix.to_string(),
        })
    }

    /// How the page links into the view `slug` with id `view_id`; `None`
    /// for a view the presenter does not publish.
    pub fn links_into(&self, slug: &str, view_id: ViewId) -> Option<ViewLinks<'_>> {
        let base = match &self.surface {
            Surface::Presenter { project_root, published } => {
                if !published.contains(slug) {
                    return None;
                }
                format!("{project_root}/{}", urlencoding::encode(slug))
            }
            Surface::Preview { project } => format!("/{}/view/{}/preview", urlencoding::encode(project), view_id.0),
        };
        // Only a link into the painted view carries the reading state.
        let carried = if view_id == self.view_id {
            self.carried_suffix.as_str()
        } else {
            ""
        };
        Some(ViewLinks { base, carried })
    }
}

/// The page's links into one view.
pub struct ViewLinks<'a> {
    base: String,
    carried: &'a str,
}

impl ViewLinks<'_> {
    /// The address landing on the element with `durable_id`.
    pub fn landing(&self, durable_id: &str) -> String {
        let id = urlencoding::encode(durable_id);
        format!("{}?at={id}{}#{id}", self.base, self.carried)
    }

    /// The href that opens a driven view at the window `window_id` with the
    /// element with durable id `id` as fragment.
    pub fn window_landing(&self, window_id: &str, id: &str) -> String {
        let window = urlencoding::encode(window_id);
        let id = urlencoding::encode(id);
        format!("{}?w={window}{}#{id}", self.base, self.carried)
    }
}

/// The links one page renders: the painted view's declared elements and
/// the project's registers, read once per page, and what the page has
/// resolved so far — a table paints many cells, each asking again.
pub struct EntityLinkCtx<'s> {
    surface: &'s LinkSurface,
    elements: HashSet<String>,
    registers: Registers,
    /// Per pointer target, the entity it stands for.
    entity_of_target: RefCell<HashMap<NodeId, Option<NodeId>>>,
    /// Per entity, its link.
    link_of_entity: RefCell<HashMap<NodeId, Option<EntityLink>>>,
    /// The unit extents of the register views placed in so far.
    extents: RefCell<UnitExtents>,
}

impl<'s> EntityLinkCtx<'s> {
    /// `None` when the painted view names no element or the project
    /// declares no register.
    pub fn build(conn: &impl crate::Reads, surface: &'s LinkSurface) -> Result<Option<Self>, IrError> {
        let conn = crate::handle::conn(conn);
        let elements: HashSet<String> = resolve_entity_link_elements(conn, surface.view_id)?.into_iter().collect();
        if elements.is_empty() {
            return Ok(None);
        }
        let registers = Registers::load(conn)?;
        if registers.is_empty() {
            return Ok(None);
        }
        Ok(Some(EntityLinkCtx {
            surface,
            elements,
            registers,
            entity_of_target: RefCell::default(),
            link_of_entity: RefCell::default(),
            extents: RefCell::default(),
        }))
    }

    /// The root the surface prefixes to a link into a view; the preview's
    /// links carry none.
    pub fn project_root(&self) -> &str {
        match &self.surface.surface {
            Surface::Presenter { project_root, .. } => project_root,
            Surface::Preview { .. } => "",
        }
    }

    /// The link of every declared element among `events`' opens.
    pub fn link_map(&self, conn: &impl crate::Reads, events: &[RenderEvent]) -> Result<ElementLinkMap, IrError> {
        let conn = crate::handle::conn(conn);
        let mut sources: Vec<NodeId> = Vec::new();
        let mut seen = HashSet::new();
        for ev in events {
            if let RenderEvent::Open { node_id, name, .. } = ev {
                if self.elements.contains(name) && seen.insert(*node_id) {
                    sources.push(*node_id);
                }
            }
        }
        let pairs = self.entities_of(conn, &sources)?;
        let entities: Vec<NodeId> = pairs.iter().map(|&(_, entity)| entity).collect();
        let links = self.links_of(conn, &entities)?;
        Ok(pairs
            .into_iter()
            .filter_map(|(source, entity)| links.get(&entity).map(|link| (source, ElementLink::Entity(link.clone()))))
            .collect())
    }

    /// Each source's one entity: every pointer edge of the source, resolved
    /// or not, leads to the same register entity. A source with any other
    /// edge — unresolved, external, or to a node that is no entity — has
    /// none.
    fn entities_of(&self, conn: &Connection, sources: &[NodeId]) -> Result<Vec<(NodeId, NodeId)>, IrError> {
        let mut targets: HashMap<NodeId, Vec<Option<i64>>> = HashMap::new();
        for batch in sources.chunks(IN_CLAUSE_CHUNK) {
            let sql = format!(
                "SELECT source_node_id, target_node_id FROM ref_edges \
                 WHERE source_node_id IN ({})",
                name_placeholders(batch.len())
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), |r| {
                Ok((NodeId(r.get(0)?), r.get::<_, Option<i64>>(1)?))
            })?;
            for row in rows {
                let (source, target) = row?;
                targets.entry(source).or_default().push(target);
            }
        }
        let mut out = Vec::new();
        for source in sources {
            let Some(edges) = targets.get(source) else {
                continue;
            };
            let mut entity = None;
            let mut one = true;
            for target in edges {
                match target.map(|t| self.entity_of_target(conn, NodeId(t))).transpose()? {
                    Some(Some(e)) if entity.is_none() || entity == Some(e) => entity = Some(e),
                    _ => one = false,
                }
            }
            if let (true, Some(entity)) = (one, entity) {
                out.push((*source, entity));
            }
        }
        Ok(out)
    }

    fn entity_of_target(&self, conn: &Connection, target: NodeId) -> Result<Option<NodeId>, IrError> {
        if let Some(&entity) = self.entity_of_target.borrow().get(&target) {
            return Ok(entity);
        }
        let entity = self.registers.entity_of(conn, target)?;
        self.entity_of_target.borrow_mut().insert(target, entity);
        Ok(entity)
    }

    /// The links of `entities`: the unit of the register's view that holds
    /// each, landing on it; none for an entity no unit holds, or in a view
    /// the surface does not link into.
    fn links_of(&self, conn: &Connection, entities: &[NodeId]) -> Result<HashMap<NodeId, EntityLink>, IrError> {
        let mut unknown: Vec<NodeId> = entities
            .iter()
            .filter(|e| !self.link_of_entity.borrow().contains_key(e))
            .copied()
            .collect();
        unknown.sort_unstable_by_key(|e| e.0);
        unknown.dedup();
        let mut by_view: HashMap<String, Vec<(NodeTarget, String)>> = HashMap::new();
        let mut node =
            conn.prepare_cached("SELECT source_file_id, doc_order, subtree_end, durable_id FROM nodes WHERE id = ?1")?;
        for &entity in &unknown {
            self.link_of_entity.borrow_mut().insert(entity, None);
            let Some((file, doc_order, subtree_end, durable_id)) = node
                .query_row(params![entity.0], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .optional()?
            else {
                continue;
            };
            let (Some(register), Some(durable_id)) = (self.registers.of_file(file), durable_id) else {
                continue;
            };
            by_view.entry(register.view.clone()).or_default().push((
                NodeTarget {
                    node_id: entity,
                    source_file_id: SourceFileId(file),
                    doc_order,
                    subtree_end,
                },
                durable_id,
            ));
        }
        for (slug, entities) in by_view {
            let Some(view_id) = find_view_id_by_name_in_conn(conn, &slug)? else {
                continue;
            };
            let Some(view) = self.surface.links_into(&slug, view_id) else {
                continue;
            };
            let targets: Vec<NodeTarget> = entities.iter().map(|(t, _)| *t).collect();
            let positions = unit_positions_with_extents(conn, view_id, &targets, &mut self.extents.borrow_mut())?;
            for (target, durable_id) in entities {
                if !positions.contains_key(&target.node_id) {
                    continue;
                }
                self.link_of_entity
                    .borrow_mut()
                    .insert(target.node_id, Some(EntityLink { href: view.landing(&durable_id) }));
            }
        }
        let cache = self.link_of_entity.borrow();
        Ok(entities
            .iter()
            .filter_map(|e| cache.get(e).cloned().flatten().map(|link| (*e, link)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presenter(view: i64) -> LinkSurface {
        let links = EntityLinks::presenter("/0002", HashSet::from(["main".to_string()]));
        LinkSurface::new(&links, ViewId(view), "&hide=apparatus").unwrap()
    }

    #[test]
    fn a_landing_in_the_painted_view_carries_the_reading_state() {
        let surface = presenter(1);
        let view = surface.links_into("main", ViewId(1)).unwrap();
        assert_eq!(view.landing("n 1"), "/0002/main?at=n%201&hide=apparatus#n%201");
    }

    #[test]
    fn a_window_landing_addresses_the_window_and_fragments_the_id() {
        let surface = presenter(1);
        let painted = surface.links_into("main", ViewId(1)).unwrap();
        assert_eq!(painted.window_landing("W 3", "n 1"), "/0002/main?w=W%203&hide=apparatus#n%201");
        let other = surface.links_into("main", ViewId(2)).unwrap();
        assert_eq!(other.window_landing("w3", "n1"), "/0002/main?w=w3#n1");
    }

    #[test]
    fn a_landing_in_another_view_carries_no_reading_state() {
        let surface = presenter(1);
        let view = surface.links_into("main", ViewId(2)).unwrap();
        assert_eq!(view.landing("n1"), "/0002/main?at=n1#n1");
    }
}
