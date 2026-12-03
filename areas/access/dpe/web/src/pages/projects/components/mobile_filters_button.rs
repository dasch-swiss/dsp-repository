use maud::{html, Markup};
use mosaic_tiles::icon::{icon, Tune};

use super::project_filters::FILTER_PANEL_ID;

/// The mobile "Filters" trigger: opens the panel on the client signal and moves focus into
/// it, with no request.
pub fn mobile_filters_button() -> Markup {
    html! {
        button
            id="project-filters-trigger"
            type="button"
            aria-controls=(FILTER_PANEL_ID)
            aria-expanded="false"
            class="btn btn-outline flex items-center gap-2 cursor-pointer"
            data-attr:aria-expanded="$_filters_open ? 'true' : 'false'"
            data-on:click="$_filters_open = true; setTimeout(() => document.getElementById('project-filters-panel').focus())"
        {
            (icon(Tune, "w-5 h-5"))
            span class="text-sm font-medium" { "Filters" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_a_button_that_opens_the_panel() {
        let out = mobile_filters_button().into_string();
        assert!(
            out.contains(r#"<button id="project-filters-trigger" type="button" aria-controls="project-filters-panel" aria-expanded="false""#),
            "{out}"
        );
        assert!(out.contains("Filters"), "{out}");
        assert!(!out.contains("<a"), "{out}");
        assert!(
            out.contains(r#"data-attr:aria-expanded="$_filters_open ? 'true' : 'false'""#),
            "{out}"
        );
        assert!(out.contains("data-on:click=\"$_filters_open = true;"), "{out}");
        assert!(!out.contains("outline-none"), "{out}");
    }
}
