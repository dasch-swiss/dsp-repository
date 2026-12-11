//! A view's viewer (`view.image_viewers`): `shared-image-viewer`'s `<image-viewer>` over the
//! images whose governed range overlaps the unit, with a light-DOM fallback
//! for a reader without JavaScript. Every address is the one the resolve
//! stored, and only `https` images are shown ([`BoundImage::is_https`]);
//! rendering makes no request (ADR-0012).

use maud::{html, Markup};
use shared_image_viewer::{SourceMeta, Viewer};

use crate::ir::error::IrError;
use crate::ir::image_query::{image_by_route_key, images_in_range, unit_ranges, BoundImage};
use crate::ir::image_viewer::{merged_options, resolve_image_viewers, ImageViewerDoc, ViewerPlace};
use crate::ir::types::{ViewId, ViewerInitial};
use crate::prefix::{IIIF_IMAGE_FALLBACK_CLASS, IIIF_IMAGE_LINKS_CLASS};
use crate::viewer::iiif_image::{self, IMAGE_PARAM, VIEWER_PARAM};
use crate::viewer::RequestParams;
use crate::ReadHandle;

/// The height in CSS pixels of the fallback's thumbnail, and of the IIIF
/// size it asks for.
const THUMBNAIL_HEIGHT: u32 = 240;

/// The DOM id of the viewer `name`: [`iiif_image::viewer_dom_id`], the id a
/// trigger targets, with `-{unit}` when the screen holds more than one unit.
pub fn viewer_dom_id(name: &str, unit: Option<usize>) -> String {
    match unit {
        Some(unit) => format!("{}-{unit}", iiif_image::viewer_dom_id(name)),
        None => iiif_image::viewer_dom_id(name),
    }
}

/// One of the view's viewers as a unit's screen shows it.
pub struct ShownViewer {
    /// The viewer's name, as a trigger route's `viewer` names it.
    pub name: String,
    /// Its accessible name.
    pub label: String,
    /// The `<image-viewer>` element, pre-escaped HTML.
    pub html: String,
    /// Whether the request's route selects it ([`VIEWER_PARAM`]).
    pub selected: bool,
}

/// The view's viewers on a unit's screen.
pub struct UnitViewers {
    /// The pane's label when the view has a pane, shown or hidden.
    pub pane_label: Option<String>,
    /// The pane, unless the reader hid it.
    pub pane: Option<ShownViewer>,
    /// The modal viewers, in the order the view lists them.
    pub modals: Vec<ShownViewer>,
}

/// The view's viewers (`view.image_viewers`) for the unit at `position`: the
/// pane, unless `pane_hidden`, and the modals, each at its initial image;
/// a modal starts its viewer only once it is shown.
/// A request whose `viewer` names one of them and whose `image` is the
/// route key of an image it can show ([`image_by_route_key`]) shows that
/// image in that viewer; any other `image` or `viewer` value renders as
/// without them. `unit` goes into the element ids on a screen holding more
/// than one unit ([`viewer_dom_id`]).
pub fn render_image_viewers_for_chunk(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    position: usize,
    params: &RequestParams,
    pane_hidden: bool,
    unit: Option<usize>,
) -> Result<UnitViewers, IrError> {
    let mut viewers = UnitViewers { pane_label: None, pane: None, modals: Vec::new() };
    let configured = resolve_image_viewers(conn, view_id)?;
    if configured.is_empty() {
        return Ok(viewers);
    }
    let unit_images = images_in_range(conn, &unit_ranges(conn, view_id, position)?)?;
    let requested = params.0.get(VIEWER_PARAM).map(String::as_str);
    for viewer in configured {
        let is_pane = viewer.place == ViewerPlace::Pane;
        if is_pane {
            viewers.pane_label = Some(viewer.label.clone());
            if pane_hidden {
                continue;
            }
        }
        let selected = match (requested, params.0.get(IMAGE_PARAM)) {
            (Some(name), Some(key)) if name == viewer.name => {
                image_by_route_key(conn, view_id, key, viewer.roles.as_deref())?.filter(BoundImage::is_https)
            }
            _ => None,
        };
        let id = viewer_dom_id(&viewer.name, unit);
        let shown = ShownViewer {
            name: viewer.name.clone(),
            label: viewer.label.clone(),
            selected: selected.is_some(),
            html: render_viewer(conn, id, &viewer, &unit_images, selected)?,
        };
        if is_pane {
            viewers.pane = Some(shown);
        } else {
            viewers.modals.push(shown);
        }
    }
    Ok(viewers)
}

/// The view's `viewer` over the unit's images, `unit_images`, as the
/// element `id` ([`viewer_dom_id`]), named by its label for assistive
/// technology; a modal viewer starts only once it is shown. With `selected`
/// it opens on that image: at its place among the unit's images when it is
/// one of them, else alone, as a trigger shows it in place.
fn render_viewer(
    conn: &ReadHandle<'_>,
    id: String,
    viewer: &ImageViewerDoc,
    unit_images: &[BoundImage],
    selected: Option<BoundImage>,
) -> Result<String, IrError> {
    let options = merged_options(conn, &format!("viewer `{id}`"), viewer)?;
    let mut images: Vec<BoundImage> = unit_images
        .iter()
        .filter(|image| image.is_https() && viewer.roles.as_ref().is_none_or(|roles| roles.contains(&image.role)))
        .cloned()
        .collect();
    // The image the viewer opens on: the selected one, which is shown alone
    // when the unit does not have it, else the initial one.
    let at = match selected {
        Some(image) => match images.iter().position(|i| i.id == image.id) {
            Some(at) => Some(at),
            None => {
                images = vec![image];
                Some(0)
            }
        },
        None => match viewer.initial {
            ViewerInitial::First => (!images.is_empty()).then_some(0),
            ViewerInitial::Empty => None,
        },
    };
    let shown: &[BoundImage] = if at.is_some() { &images } else { &[] };
    let sources = shown.iter().map(BoundImage::info_url).collect();
    let meta = shown
        .iter()
        .map(|image| SourceMeta { label: Some(image.name()), href: image.href().to_string() })
        .collect();
    let mut element = Viewer::new(id, sources)
        .label(&viewer.label)
        .options(options)
        .source_meta(meta)
        .lazy(viewer.place == ViewerPlace::Modal);
    if let Some(at) = at.filter(|at| *at > 0) {
        element = element.page(u32::try_from(at + 1).unwrap_or(u32::MAX));
    }
    if !images.is_empty() {
        element = element.fallback(fallback(&images, at));
    }
    Ok(html! {
        (element)
    }
    .into_string())
}

/// What a reader without JavaScript sees: a thumbnail of the image the
/// viewer opens on (`at`), then a link to every further one; with none, a
/// link to each. An image is named by [`BoundImage::name`].
fn fallback(images: &[BoundImage], at: Option<usize>) -> Markup {
    let thumbnail = at.map(|at| &images[at]);
    let rest: Vec<&BoundImage> = images
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != at)
        .map(|(_, image)| image)
        .collect();
    html! {
        div class=(IIIF_IMAGE_FALLBACK_CLASS) {
            @if let Some(image) = thumbnail {
                a href=(image.href()) {
                    img src=(image.thumbnail_url(THUMBNAIL_HEIGHT))
                        width=(THUMBNAIL_HEIGHT)
                        height=(THUMBNAIL_HEIGHT)
                        alt=(image.name())
                        style="object-fit: contain"
                        loading="lazy"
                        decoding="async"
                        referrerpolicy="no-referrer";
                }
            }
            @if !rest.is_empty() {
                ul class=(IIIF_IMAGE_LINKS_CLASS) {
                    @for image in &rest {
                        li {
                            a href=(image.href()) { (image.name()) }
                        }
                    }
                }
            }
        }
    }
}
