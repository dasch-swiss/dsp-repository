//! A text slot's element field `elements.{name}.iiif_image`: the images governing each such
//! element, painted as thumbnails or links ([`paint_images`]) right after the element's `Open`, so
//! the group sits inside the element and shows and hides with it.

use std::collections::{HashMap, HashSet};

use crate::ir::error::IrError;
use crate::ir::image_query::images_for_nodes;
use crate::ir::image_viewer::trigger_context;
use crate::ir::types::{NodeId, RenderEvent, ViewId};
use crate::ir::view_config::resolve_element_images;
use crate::processing::dt_value::IiifImageSpec;
use crate::viewer::iiif_image::{paint_images, TriggerContext};
use crate::ReadHandle;

/// The view's image fields and the viewers their links may target, read once per screen.
pub(crate) struct ElementImages {
    specs: HashMap<String, IiifImageSpec>,
    triggers: TriggerContext,
}

impl ElementImages {
    pub(crate) fn read(conn: &ReadHandle<'_>, view_id: ViewId) -> Result<Self, IrError> {
        let specs = resolve_element_images(conn, view_id)?;
        let triggers = if specs.is_empty() {
            TriggerContext::default()
        } else {
            trigger_context(conn, view_id)?
        };
        Ok(Self { specs, triggers })
    }

    /// `events` with a [`RenderEvent::IiifImages`] after the `Open` of each element the view
    /// paints images for and some image governs. An element in `reopened` is not at its own
    /// position (an ancestor reopened above the unit, a milestone carried in), so it gets none.
    pub(crate) fn insert(
        &self,
        conn: &ReadHandle<'_>,
        events: Vec<RenderEvent>,
        reopened: &HashSet<NodeId>,
    ) -> Result<Vec<RenderEvent>, IrError> {
        if self.specs.is_empty() {
            return Ok(events);
        }
        let painted: Vec<NodeId> = events
            .iter()
            .filter_map(|event| match event {
                RenderEvent::Open { node_id, name, .. }
                    if self.specs.contains_key(name) && !reopened.contains(node_id) =>
                {
                    Some(*node_id)
                }
                _ => None,
            })
            .collect();
        if painted.is_empty() {
            return Ok(events);
        }
        // Only the nodes `painted` holds have images here, so a reopened one finds none.
        let images = images_for_nodes(conn, &painted)?;
        let mut out = Vec::with_capacity(events.len() + images.len());
        for event in events {
            let group = match &event {
                RenderEvent::Open { node_id, name, .. } => images
                    .get(node_id)
                    .zip(self.specs.get(name))
                    .map(|(images, spec)| paint_images(spec, images, &self.triggers)),
                _ => None,
            };
            out.push(event);
            if let Some(html) = group.filter(|html| !html.is_empty()) {
                out.push(RenderEvent::IiifImages { html });
            }
        }
        Ok(out)
    }
}
