//! The reading screen's image viewers, in DaTEI's chrome: the image pane
//! beside the text, the modal viewers after the reading body, and their
//! controls in the unit navigation (a button per modal, the pane's
//! show/hide form). Every state is a URL: a route that selects a modal
//! renders it open, as an overlay a reader without JavaScript closes by
//! its link (ADR-0004).

use maud::{html, Markup, PreEscaped};

use super::project_root::ProjectRoot;
use super::reading_state::ReadingState;
use crate::prefix::{POPOVER_BODY_CLASS, POPOVER_CLASS, POPOVER_CLOSE_CLASS, POPOVER_HEAD_CLASS, POPOVER_LABEL_CLASS};
use crate::viewer::carried_query::{PANE_OFF, PANE_PARAM};
use crate::viewer::iiif_image_viewer::{ShownViewer, UnitViewers};

/// The class of a modal viewer's popover.
pub const IMAGE_MODAL_CLASS: &str = "datei-image-modal";
/// The class of a modal the route selects: the chrome shows it as an
/// overlay while it is not an open popover, so it shows without JavaScript.
pub const IMAGE_MODAL_OPEN_CLASS: &str = "datei-image-modal-open";

/// With JavaScript, a modal the route selects opens as a popover, its
/// overlay class dropped.
const OPEN_ON_LOAD: &str = "el.classList.remove('datei-image-modal-open'); el.showPopover()";

/// On a reading route, closing the modal whose viewer the address names
/// (`data-viewer-name`) replaces the address by the route without `image`
/// and `viewer` (`data-close-href`); focus on the body or still inside the
/// hidden modal returns to the modal's button in the unit navigation.
const ON_TOGGLE: &str = "evt.newState === 'closed' \
    && new URLSearchParams(location.search).get('viewer') === el.dataset.viewerName \
    && history.replaceState(history.state, '', el.dataset.closeHref); \
    evt.newState === 'closed' \
    && (document.activeElement === document.body || el.contains(document.activeElement)) \
    && document.getElementById(el.id + '-opener')?.focus()";

/// The `id` of the popover holding the modal viewer `name`.
pub fn image_modal_id(name: &str) -> String {
    format!("datei-image-modal-{name}")
}

/// The image pane: the viewer beside the text, named by its label.
pub fn image_pane(pane: &ShownViewer) -> Markup {
    html! {
        aside.datei-image-pane aria-label=(pane.label) data-ignore { (PreEscaped(&pane.html)) }
    }
}

/// The modal viewers of the unit on screen. `close` is the unit's reading
/// route without `image` and `viewer`, where an open modal's close link
/// goes; closing the modal the address names replaces the address by it.
pub fn image_modals(viewers: &UnitViewers, close: &str) -> Markup {
    html! {
        @for modal in &viewers.modals {
            (image_modal(modal, image_modal_id(&modal.name), Some(close)))
        }
    }
}

/// The view's viewers after a unit's grid on a screen that is no reading
/// route (the Configurator preview, the reproduction dump), which may hold
/// several units: the pane, then each modal closed with its button, every
/// id carrying `unit`.
pub fn preview_viewers(viewers: &UnitViewers, unit: usize) -> Markup {
    html! {
        @if let Some(pane) = &viewers.pane { (image_pane(pane)) }
        @for modal in &viewers.modals {
            @let id = format!("{}-{unit}", image_modal_id(&modal.name));
            button.slot-toggle.slot-popover type="button" popovertarget=(id) { (modal.label) }
            (image_modal(modal, id, None))
        }
    }
}

/// The modal `modal` as the popover `id`. On a reading route (`close`, the
/// route without `image` and `viewer`) a selected modal renders open, and
/// closing the modal the address names replaces the address by `close`.
fn image_modal(modal: &ShownViewer, id: String, close: Option<&str>) -> Markup {
    let open = close.filter(|_| modal.selected);
    let label_id = format!("{id}-label");
    let class = if open.is_some() {
        format!("{POPOVER_CLASS} {IMAGE_MODAL_CLASS} {IMAGE_MODAL_OPEN_CLASS}")
    } else {
        format!("{POPOVER_CLASS} {IMAGE_MODAL_CLASS}")
    };
    html! {
        div popover
            id=(id)
            class=(class)
            role="dialog"
            aria-labelledby=(label_id)
            data-init=[open.map(|_| OPEN_ON_LOAD)]
            data-on:toggle=[close.map(|_| ON_TOGGLE)]
            data-viewer-name=[close.map(|_| modal.name.as_str())]
            data-close-href=[close]
        {
            div class=(POPOVER_HEAD_CLASS) {
                span class=(POPOVER_LABEL_CLASS) id=(label_id) { (modal.label) }
                @if let Some(close) = open {
                    a class=(POPOVER_CLOSE_CLASS) href=(close) aria-label="Close" autofocus {
                        span aria-hidden="true" { "×" }
                    }
                } @else {
                    button
                        class=(POPOVER_CLOSE_CLASS)
                        type="button"
                        popovertarget=(id)
                        popovertargetaction="hide"
                        aria-label="Close"
                        autofocus
                    {
                        span aria-hidden="true" { "×" }
                    }
                }
            }
            div class=(POPOVER_BODY_CLASS) data-ignore { (PreEscaped(&modal.html)) }
        }
    }
}

/// The unit navigation's viewer controls: the pane's show/hide form, a GET
/// to this unit that keeps the rest of the reading state, then one button
/// per modal viewer, opening it. Empty for a view without viewers.
pub fn viewer_controls(root: &ProjectRoot, view: &str, state: &ReadingState, viewers: &UnitViewers) -> Markup {
    let (action, position) = state.form_target(root, view);
    let hidden = state.carried.pane_hidden();
    html! {
        @if let Some(label) = &viewers.pane_label {
            form.slot-toggles.pane-toggle method="get" action=(action) {
                @for (name, value) in state.hidden_inputs(position, Some(PANE_PARAM)) {
                    input type="hidden" name=(name) value=(value);
                }
                // Showing the pane submits no `pane`.
                @if hidden {
                    button.slot-toggle type="submit" aria-pressed="false" { (label) }
                } @else {
                    button
                        .slot-toggle
                        type="submit"
                        name=(PANE_PARAM)
                        value=(PANE_OFF)
                        aria-pressed="true"
                    { (label) }
                }
            }
        }
        @for modal in &viewers.modals {
            button
                .slot-toggle
                .slot-popover
                id={ (image_modal_id(&modal.name)) "-opener" }
                type="button"
                popovertarget=(image_modal_id(&modal.name))
            { (modal.label) }
        }
    }
}
