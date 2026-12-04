//! What a page shows of a project's chrome theme: the stylesheets it links and the header's logo.
//! `datei-server` validates the theme once at start and serves `theme.css` and `logo.svg`.

/// A project's validated theme, as its pages link it.
pub struct LoadedTheme {
    /// Where the header's logo links; without it the logo is an image
    /// beside the title.
    pub home_url: Option<String>,
    /// The stylesheets of the bundled families the theme uses, then
    /// `theme.css` with its digest as `?v=`, in the order the page links
    /// them.
    pub stylesheets: Vec<String>,
    /// Whether the theme has a logo, served as `logo.svg`.
    pub logo: bool,
}

impl LoadedTheme {
    pub fn has_logo(&self) -> bool {
        self.logo
    }
}
