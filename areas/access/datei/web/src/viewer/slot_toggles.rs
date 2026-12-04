//! The show/hide forms: a GET to the current unit that keeps the rest of
//! the reading state in hidden inputs and lets a button set the one key it
//! toggles. A button is pressed while what it toggles is shown.
//!
//! The slot form, on both surfaces, sets `hide-slot` to the list with one
//! slot toggled, and leaves it out when that list is empty. The panel
//! form, in the presenter, sets `panel`. Each key is its own form, so a
//! button submits every other key unchanged.

use maud::{html, Markup};

use super::carried_query::CarriedQuery;
use super::HighlightSpec;

/// One button per hideable slot: the show/hide form, then the popover
/// buttons. `position` holds the inputs that address the current unit; the
/// highlight and the carried query, apart from `hide-slot`, follow.
pub fn render_slot_toggles(
    action: &str,
    position: Vec<(&'static str, String)>,
    highlight: &HighlightSpec,
    carried: &CarriedQuery,
) -> Markup {
    let inputs = hidden_inputs(position, highlight, carried, Some("hide-slot"));
    html! {
        @if {
            carried
                .hideable_slots()
                .iter()
                .any(|slot| !carried.is_popover_slot(&slot.name))
        } { (slot_toggles_form(action, &inputs, carried)) }
        (popover_buttons(carried))
    }
}

/// The show/hide form of the hideable slots a popover does not show, over
/// the hidden `inputs` of a form that keeps the reading state apart from
/// `hide-slot`.
pub fn slot_toggles_form(action: &str, inputs: &[(String, String)], carried: &CarriedQuery) -> Markup {
    let hidden = carried.hidden_slots();
    let slots = carried.hideable_slots();
    let toggled = |name: &str| {
        slots
            .iter()
            .filter(|slot| !carried.is_popover_slot(&slot.name))
            .filter(|slot| (slot.name == name) != hidden.contains(&slot.name))
            .map(|slot| slot.name.as_str())
            .collect::<Vec<_>>()
            .join(",")
    };
    html! {
        form #slot-toggles.slot-toggles method="get" action=(action) {
            @for (name, value) in inputs {
                input type="hidden" name=(name) value=(value);
            }
            @for slot in slots.iter().filter(|slot| !carried.is_popover_slot(&slot.name)) {
                @let value = toggled(&slot.name);
                @let pressed = if hidden.contains(&slot.name) { "false" } else { "true" };
                // Hiding nothing submits no `hide-slot`: the form's hidden
                // inputs leave it out.
                @if value.is_empty() {
                    button.slot-toggle type="submit" aria-pressed=(pressed) { (slot.label) }
                } @else {
                    button
                        .slot-toggle
                        type="submit"
                        name="hide-slot"
                        value=(value)
                        aria-pressed=(pressed)
                    { (slot.label) }
                }
            }
        }
    }
}

/// One button per hideable slot a popover shows, opening it; empty when
/// there is none.
pub fn popover_buttons(carried: &CarriedQuery) -> Markup {
    html! {
        @for slot in {
            carried
                .hideable_slots()
                .iter()
                .filter(|slot| carried.is_popover_slot(&slot.name))
        } {
            button.slot-toggle.slot-popover type="button" popovertarget=(popover_id(&slot.name)) {
                (slot.label)
            }
        }
    }
}

/// The `id` of the popover that shows `slot`.
pub fn popover_id(slot: &str) -> String {
    format!("slot-popover-{}", urlencoding::encode(slot))
}

/// The hidden inputs of a form that keeps the reading state: `position`,
/// the highlight and the carried query without `except`, the key the
/// form's own controls set.
pub fn hidden_inputs(
    position: Vec<(&'static str, String)>,
    highlight: &HighlightSpec,
    carried: &CarriedQuery,
    except: Option<&str>,
) -> Vec<(String, String)> {
    position
        .into_iter()
        .chain(highlight.pairs())
        .map(|(key, value)| (key.to_string(), value))
        .chain(
            carried
                .pairs()
                .into_iter()
                .filter(|(key, _)| Some(key.as_ref()) != except)
                .map(|(key, value)| (key.into_owned(), value)),
        )
        .collect()
}
