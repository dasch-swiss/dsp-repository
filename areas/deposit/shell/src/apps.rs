//! The deposit host's two apps and the base each serves its pages under. Every path of either app,
//! route template, link, form action and redirect alike, is built from its base here.
//!
//! A static path comes from [`editor_path!`] or [`bridge_path!`], which expand to a `&'static str`
//! as route tables and the page-URL normalizer need. A dynamic one is built with inline capture,
//! `format!("{EDITOR}/projects/{shortcode}")`, never with a macro inside `format!`: a format string
//! expanded from a macro cannot capture variables.

/// The metadata editor's base.
pub const EDITOR: &str = "/editor";

/// The VRE bridge's base.
pub const VRE_BRIDGE: &str = "/vre-bridge";

/// A static path of the metadata editor: [`EDITOR`] followed by `$rest`, which is empty or starts
/// with `/` (checked at compile time). `concat!` takes only literals, so the base is spelled here
/// again; a test holds it equal to [`EDITOR`].
#[macro_export]
macro_rules! editor_path {
    ($rest:literal) => {{
        const _: () = assert!(
            matches!($rest.as_bytes(), [] | [b'/', ..]),
            "an app path is empty or starts with `/`"
        );
        concat!("/editor", $rest)
    }};
}

/// A static path of the VRE bridge: [`VRE_BRIDGE`] followed by `$rest`, which is empty or starts
/// with `/` (checked at compile time). `concat!` takes only literals, so the base is spelled here
/// again; a test holds it equal to [`VRE_BRIDGE`].
#[macro_export]
macro_rules! bridge_path {
    ($rest:literal) => {{
        const _: () = assert!(
            matches!($rest.as_bytes(), [] | [b'/', ..]),
            "an app path is empty or starts with `/`"
        );
        concat!("/vre-bridge", $rest)
    }};
}

pub use crate::{bridge_path, editor_path};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_each_macro_spells_its_apps_base() {
        assert_eq!(editor_path!(""), EDITOR);
        assert_eq!(bridge_path!(""), VRE_BRIDGE);
    }

    #[test]
    fn test_each_macro_appends_the_rest_to_its_base() {
        assert_eq!(editor_path!("/projects"), "/editor/projects");
        assert_eq!(bridge_path!("/history"), "/vre-bridge/history");
    }
}
