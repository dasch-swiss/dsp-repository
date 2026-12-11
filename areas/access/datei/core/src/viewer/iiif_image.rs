//! The thumbnails and links of the images governing an element, for the value part `iiif_image` and
//! the element field `elements.{name}.iiif_image` alike, and the viewer each one shows its image
//! in.
//!
//! Each image is a real `<a href>` to its permalink or full image, so it works without JavaScript.
//! A link that targets a viewer is a link to the reading route of the unit on screen with the image
//! and the viewer in its query ([`IMAGE_PARAM`], [`VIEWER_PARAM`]), which renders that image in
//! that viewer; the route is filled per request ([`crate::ir::nav_prepared::UNIT_ROUTE_MARK`]). It
//! carries `shared-image-viewer`'s trigger protocol (`data-iv-target`, `data-iv-source`,
//! `data-iv-label`, and `data-iv-href`, the image's own address), whose script turns a primary
//! click on it into that viewer showing the image in place.

use crate::ir::image_query::BoundImage;
use crate::ir::nav_prepared::UNIT_ROUTE_MARK;
use crate::prefix::{IIIF_IMAGE_CLASS, IIIF_IMAGE_LABEL_CLASS, IIIF_IMAGE_VIEWER_ID_PREFIX};
use crate::processing::dom_generator_ir::{attr_escape, text_escape};
use crate::processing::dt_value::{IiifImageDisplay, IiifImageSpec};

/// The reading route's parameter naming the image a viewer shows, by its
/// `route_key`; read from the request, never carried to another unit.
pub const IMAGE_PARAM: &str = "image";
/// The reading route's parameter naming the viewer of the view that shows
/// [`IMAGE_PARAM`]'s image; read from the request, never carried.
pub const VIEWER_PARAM: &str = "viewer";

/// The DOM id of the view's viewer `name`. A trigger targets a viewer by
/// this id alone: on a screen whose viewers' ids carry the unit, its
/// triggers stay plain links, as the component treats a target it cannot
/// find.
pub fn viewer_dom_id(name: &str) -> String {
    format!("{IIIF_IMAGE_VIEWER_ID_PREFIX}{name}")
}

/// A viewer a trigger may target: its name and the image roles it shows
/// (`None`: every role).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerViewer {
    pub name: String,
    pub roles: Option<Vec<String>>,
}

/// The viewers of a view that a thumbnail or link can target, read from the
/// view's configuration. Targets resolve from it alone, never from what a
/// request shows, so a painting that records it replays the same.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TriggerContext {
    pub viewers: Vec<TriggerViewer>,
}

impl TriggerContext {
    /// The DOM id of the viewer `name` when the view has it and it shows
    /// `role`; `None` leaves the link plain.
    pub fn target(&self, name: &str, role: &str) -> Option<String> {
        self.viewers
            .iter()
            .find(|viewer| viewer.name == name)
            .filter(|viewer| viewer.roles.as_ref().is_none_or(|roles| roles.iter().any(|r| r == role)))
            .map(|viewer| viewer_dom_id(&viewer.name))
    }
}

/// Whether `spec`'s role and label filters keep `image`.
fn keeps(spec: &IiifImageSpec, image: &BoundImage) -> bool {
    spec.roles.as_ref().is_none_or(|roles| roles.contains(&image.role))
        && spec
            .labels
            .as_ref()
            .is_none_or(|labels| image.label.as_ref().is_some_and(|label| labels.contains(label)))
}

/// The `<span class="datei-iiif-image">` group of one `<a href>` per image of
/// `images` that `spec` keeps, in order, with nothing between them; empty
/// when it keeps none. The image's name ([`BoundImage::name`]) is a
/// thumbnail's `alt`. A link shows its configured text, else the
/// name; a text that differs is followed by the name as visually hidden
/// text, so the accessible name starts with what the link shows (WCAG 2.5.3,
/// Label in Name) and never replaces it. Every value is escaped, and
/// only `https` images are painted ([`BoundImage::is_https`]).
pub fn paint_images(spec: &IiifImageSpec, images: &[BoundImage], triggers: &TriggerContext) -> String {
    let mut links = String::new();
    for image in images.iter().filter(|image| keeps(spec, image) && image.is_https()) {
        let name = image.name();
        let target = spec
            .viewer()
            .and_then(|viewer| Some((viewer, triggers.target(viewer, &image.role)?)));
        match target {
            Some((viewer, target)) => links.push_str(&format!(
                "<a href=\"{UNIT_ROUTE_MARK}{IMAGE_PARAM}={}&amp;{VIEWER_PARAM}={}\" data-iv-href=\"{}\" \
                 data-iv-target=\"{}\" data-iv-source=\"{}\" data-iv-label=\"{}\"",
                attr_escape(&urlencoding::encode(&image.route_key)),
                attr_escape(&urlencoding::encode(viewer)),
                attr_escape(image.href()),
                attr_escape(&target),
                attr_escape(&image.info_url()),
                attr_escape(&name),
            )),
            None => links.push_str(&format!("<a href=\"{}\"", attr_escape(image.href()))),
        }
        match spec.display {
            IiifImageDisplay::Thumbnail => {
                let height = spec.height();
                links.push_str(&format!(
                    "><img src=\"{}\" width=\"{height}\" height=\"{height}\" alt=\"{}\" \
                     style=\"object-fit: contain\" loading=\"lazy\" decoding=\"async\" \
                     referrerpolicy=\"no-referrer\"></a>",
                    attr_escape(&image.thumbnail_url(height)),
                    attr_escape(&name),
                ));
            }
            IiifImageDisplay::Link => {
                let text = spec.text().unwrap_or(&name);
                links.push_str(&format!(">{}", text_escape(text)));
                if text != name {
                    links.push_str(&format!(
                        "<span class=\"{IIIF_IMAGE_LABEL_CLASS}\">, {}</span>",
                        text_escape(&name)
                    ));
                }
                links.push_str("</a>");
            }
        }
    }
    if links.is_empty() {
        return links;
    }
    match spec.class() {
        Some(class) => format!("<span class=\"{IIIF_IMAGE_CLASS} {}\">{links}</span>", attr_escape(class)),
        None => format!("<span class=\"{IIIF_IMAGE_CLASS}\">{links}</span>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(id: i64, role: &str, label: Option<&str>, permalink: Option<&str>) -> BoundImage {
        BoundImage {
            id,
            role: role.into(),
            service_url: format!("https://iiif.invalid/{id}"),
            full_url: format!("https://iiif.invalid/{id}/full/max/0/default.jpg"),
            permalink: permalink.map(Into::into),
            label: label.map(Into::into),
            source_label: None,
            licence: None,
            route_key: format!("{id:016x}"),
            number: id,
        }
    }

    fn spec(display: IiifImageDisplay) -> IiifImageSpec {
        IiifImageSpec {
            display,
            roles: None,
            labels: None,
            height: None,
            text: None,
            viewer: None,
            class: None,
        }
    }

    fn page_viewer() -> TriggerContext {
        TriggerContext {
            viewers: vec![TriggerViewer { name: "page".into(), roles: Some(vec!["facsimile".into()]) }],
        }
    }

    #[test]
    fn test_thumbnail_is_a_sized_lazy_image_named_by_the_label() {
        let images = [image(1, "facsimile", Some("fol. 1r"), None)];
        let html = paint_images(&spec(IiifImageDisplay::Thumbnail), &images, &TriggerContext::default());
        assert_eq!(
            html,
            "<span class=\"datei-iiif-image\"><a href=\"https://iiif.invalid/1/full/max/0/default.jpg\">\
             <img src=\"https://iiif.invalid/1/full/,120/0/default.jpg\" width=\"120\" height=\"120\" \
             alt=\"fol. 1r\" style=\"object-fit: contain\" loading=\"lazy\" decoding=\"async\" \
             referrerpolicy=\"no-referrer\"></a></span>"
        );
    }

    #[test]
    fn test_link_shows_its_text_then_the_label_as_hidden_text() {
        let images = [image(
            1,
            "facsimile",
            Some("fol. 1r"),
            Some("https://iiif.invalid/item/1"),
        )];
        let mut link = spec(IiifImageDisplay::Link);
        link.text = Some("Facsimile".into());
        assert_eq!(
            paint_images(&link, &images, &TriggerContext::default()),
            "<span class=\"datei-iiif-image\"><a href=\"https://iiif.invalid/item/1\">Facsimile\
             <span class=\"datei-iiif-image-label\">, fol. 1r</span></a></span>"
        );
    }

    #[test]
    fn test_link_without_text_shows_the_name_of_each_image_in_order() {
        let images = [
            image(1, "facsimile", Some("fol. 1r"), None),
            image(2, "facsimile", None, None),
        ];
        let html = paint_images(&spec(IiifImageDisplay::Link), &images, &TriggerContext::default());
        assert!(
            html.contains(
                "default.jpg\">fol. 1r</a><a href=\"https://iiif.invalid/2/full/max/0/default.jpg\">Image 2</a>"
            ),
            "{html}"
        );
    }

    #[test]
    fn test_target_needs_a_viewer_of_the_name_that_shows_the_role() {
        let images = [
            image(1, "facsimile", Some("p"), None),
            image(2, "photo", Some("q"), None),
        ];
        let mut link = spec(IiifImageDisplay::Link);
        link.viewer = Some("page".into());
        let html = paint_images(&link, &images, &page_viewer());
        assert!(
            html.contains(
                "<a href=\"\u{5}image=0000000000000001&amp;viewer=page\" \
                 data-iv-href=\"https://iiif.invalid/1/full/max/0/default.jpg\" \
                 data-iv-target=\"datei-iiif-image-viewer-page\" data-iv-source=\"https://iiif.invalid/1/info.json\" \
                 data-iv-label=\"p\">p</a>"
            ),
            "{html}"
        );
        assert_eq!(
            html.matches("data-iv-target").count(),
            1,
            "the photo stays a plain link: {html}"
        );
        link.viewer = Some("missing".into());
        assert!(!paint_images(&link, &images, &page_viewer()).contains("data-iv-"));
    }

    #[test]
    fn test_filters_keep_roles_and_labels() {
        let images = [
            image(1, "facsimile", Some("a"), None),
            image(2, "photo", Some("b"), None),
            image(3, "facsimile", None, None),
        ];
        let mut link = spec(IiifImageDisplay::Link);
        link.roles = Some(vec!["facsimile".into()]);
        let html = paint_images(&link, &images, &TriggerContext::default());
        assert!(
            html.contains(">a</a>") && html.contains(">Image 3</a>") && !html.contains(">b</a>"),
            "{html}"
        );
        link.labels = Some(vec!["a".into()]);
        assert_eq!(
            paint_images(&link, &images, &TriggerContext::default()).matches("<a ").count(),
            1
        );
        link.labels = Some(vec!["none".into()]);
        assert_eq!(paint_images(&link, &images, &TriggerContext::default()), "");
    }

    #[test]
    fn test_an_image_whose_address_is_not_https_is_left_out() {
        let mut images = [
            image(1, "facsimile", Some("a"), Some("javascript:alert(1)")),
            image(2, "facsimile", Some("b"), None),
        ];
        images[1].service_url = "http://iiif.invalid/2".into();
        assert_eq!(
            paint_images(&spec(IiifImageDisplay::Link), &images, &TriggerContext::default()),
            ""
        );
        images[0].permalink = None;
        let html = paint_images(&spec(IiifImageDisplay::Link), &images, &TriggerContext::default());
        assert!(html.contains(">a</a>") && !html.contains(">b</a>"), "{html}");
    }

    #[test]
    fn test_every_value_is_escaped() {
        let mut evil = image(1, "facsimile", Some("<b>\"&"), Some("https://iiif.invalid/\"><x>"));
        evil.service_url = "https://iiif.invalid/\"".into();
        let mut link = spec(IiifImageDisplay::Link);
        link.text = Some("<i>".into());
        link.class = Some("c\"".into());
        link.viewer = Some("page".into());
        let triggers = TriggerContext {
            viewers: vec![TriggerViewer { name: "page".into(), roles: None }],
        };
        let html = paint_images(&link, &[evil], &triggers);
        assert!(
            !html.contains("<b>") && !html.contains("<i>") && !html.contains("<x>"),
            "{html}"
        );
        assert!(html.contains("class=\"datei-iiif-image c&quot;\""), "{html}");
        assert!(
            html.contains("data-iv-source=\"https://iiif.invalid/&quot;/info.json\""),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"datei-iiif-image-label\">, &lt;b&gt;\"&amp;</span>"),
            "{html}"
        );
    }
}
