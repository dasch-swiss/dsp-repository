//! An image bound to the edition, as the renderer shows it. `datei-store`'s
//! `ir::image_query` reads them; every address is the one the resolve stored,
//! so showing an image makes no request (ADR-0012).

/// An image bound to the edition, as a viewer or a link shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundImage {
    /// `image.id`: the same image bound by two anchors has one id. A later
    /// resolve may renumber it, so it holds only within one read.
    pub id: i64,
    pub role: String,
    /// The IIIF Image API service URL, without `/info.json`.
    pub service_url: String,
    pub full_url: String,
    pub permalink: Option<String>,
    /// The table row's label, else the rule's.
    pub label: Option<String>,
    /// The source's label and licence.
    pub source_label: Option<String>,
    pub licence: Option<String>,
    /// `image.route_key`: the image's address in a reading route's `image`
    /// parameter, unique in the project and kept by a rebuild.
    pub route_key: String,
    /// `image_anchor.number`: the anchor's place (1-based) among its file's
    /// anchors of its role, which names an unlabelled image wherever it is
    /// shown.
    pub number: i64,
}

impl BoundImage {
    /// Where a reader opens the image outside a viewer: its permalink, else
    /// the full image.
    pub fn href(&self) -> &str {
        self.permalink.as_deref().unwrap_or(&self.full_url)
    }

    /// The IIIF Image API `info.json` a viewer opens.
    pub fn info_url(&self) -> String {
        format!("{}/info.json", self.service_url)
    }

    /// The image scaled to `height` pixels. The `,h` size is valid in Image
    /// API 2 and 3, so the source's version does not matter.
    pub fn thumbnail_url(&self, height: u32) -> String {
        format!("{}/full/,{height}/0/default.jpg", self.service_url)
    }

    /// The name a link, a thumbnail or a viewer shows for the image: its
    /// label, else "Image" and its [`number`](Self::number).
    pub fn name(&self) -> String {
        self.label.clone().unwrap_or_else(|| format!("Image {}", self.number))
    }

    /// Whether every address a reader follows or a viewer opens is `https`
    /// (the full image or permalink, and the service), whatever wrote the
    /// read model. An image that is not is never shown.
    pub fn is_https(&self) -> bool {
        [self.href(), self.service_url.as_str()]
            .iter()
            .all(|url| url.starts_with("https://"))
    }
}
