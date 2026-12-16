//! The reader-toggle controls of a view, and the attributes that carry the
//! toggles' states onto the edition.
//!
//! Each toggle is its own GET form to the current unit that keeps the rest
//! of the reading state in hidden inputs and names its control in `focus`,
//! so the answering page focuses the control again. The control submits
//! its form on change.

use maud::{html, Markup, PreEscaped, Render};

use super::carried_query::CarriedQuery;
use super::focus::{Focus, FOCUS_PARAM};
use crate::config::Toggle;
use crate::prefix::{
    toggle_control_id, toggle_label_id, toggle_param, LEVEL_ATTR_PREFIX, TOGGLE_ATTR_PREFIX, TOGGLE_CLASS,
};

/// The `onchange` of a control that submits its own form.
pub const SUBMIT_ON_CHANGE: &str = "this.form.requestSubmit()";

/// One form per toggle in definition order. `inputs` yields the hidden
/// inputs that keep the reading state apart from the one key it is given:
/// the toggle's own parameter.
#[allow(clippy::type_complexity)]
pub fn toggle_controls(
    toggles: &[Toggle],
    carried: &CarriedQuery,
    action: &str,
    inputs: &dyn Fn(Option<&str>) -> Vec<(String, String)>,
    focus: &Focus,
) -> Markup {
    html! {
        @for toggle in toggles {
            @let param = toggle_param(&toggle.name);
            @let state = carried
                .toggle_states()
                .iter()
                .find(|s| s.name == toggle.name)
                .map(|s| s.state.as_str());
            @let id = toggle_control_id(&toggle.name);
            @let label_id = toggle_label_id(&toggle.name);
            form class=(TOGGLE_CLASS) method="get" action=(action) {
                @for (name, value) in inputs(Some(&param)) {
                    input type="hidden" name=(name) value=(value);
                }
                input type="hidden" name=(FOCUS_PARAM) value=(id);
                @if let [option] = toggle.options.as_slice() {
                    fieldset {
                        legend id=(label_id) { (toggle.label) }
                        input
                            type="checkbox"
                            name=(param)
                            value=(option.name)
                            id=(id)
                            checked[state == Some(option.name.as_str())]
                            onchange=(SUBMIT_ON_CHANGE)
                            autofocus[focus.is(&id)];
                        label for=(id) { (option.label) }
                    }
                } @else {
                    label for=(id) id=(label_id) { (toggle.label) }
                    select name=(param) id=(id) onchange=(SUBMIT_ON_CHANGE) autofocus[focus.is(&id)] {
                        @for option in &toggle.options {
                            option value=(option.name) selected[state == Some(option.name.as_str())] {
                                (option.label)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// `(data-datei-toggle-{name}, state)` for every toggle, defaults included,
/// then `(data-datei-level-{realisation}, level)` for every realisation that
/// shows a level, in name order.
fn toggle_state_attributes(carried: &CarriedQuery) -> Vec<(String, String)> {
    let toggles = carried
        .toggle_states()
        .iter()
        .map(|t| (format!("{TOGGLE_ATTR_PREFIX}{}", t.name), t.state.clone()));
    let levels = carried
        .selected_levels()
        .iter()
        .map(|(realisation, level)| (format!("{LEVEL_ATTR_PREFIX}{realisation}"), level.to_string()));
    toggles.chain(levels).collect()
}

/// `<tag {attrs} {toggle state attributes}>{content}</tag>`: the element
/// that carries the toggles' states and the selected levels for the
/// edition's CSS to select on. Maud cannot name attributes it only learns
/// at run time, so the element is assembled here. `tag` and `attrs` names
/// are the caller's literals; the state attribute names are built from
/// validated toggle and realisation names (`[a-z0-9_-]`). A `None` value is
/// a boolean attribute; values are escaped.
pub fn with_toggle_state(
    tag: &str,
    attrs: &[(&str, Option<&str>)],
    content: impl Render,
    carried: &CarriedQuery,
) -> Markup {
    let escaped = |value: &str| {
        html! {
            (value)
        }
        .into_string()
    };
    let mut open = format!("<{tag}");
    for (name, value) in attrs {
        match value {
            Some(value) => open.push_str(&format!(" {name}=\"{}\"", escaped(value))),
            None => open.push_str(&format!(" {name}")),
        }
    }
    for (name, value) in toggle_state_attributes(carried) {
        debug_assert!(
            name.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'),
            "attribute name {name:?} is not [a-z0-9_-]"
        );
        open.push_str(&format!(" {name}=\"{}\"", escaped(&value)));
    }
    PreEscaped(format!("{open}>{}</{tag}>", content.render().into_string()))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::config::ToggleOption;

    fn opt(name: &str, label: &str) -> ToggleOption {
        ToggleOption::new(name, label)
    }

    fn notes() -> Toggle {
        Toggle {
            name: "notes".into(),
            label: "Notes".into(),
            options: vec![opt("on", "Show notes")],
            default: None,
        }
    }

    fn script() -> Toggle {
        Toggle {
            name: "script".into(),
            label: "Script".into(),
            options: vec![opt("roman", "Roman"), opt("fraktur", "Fraktur")],
            default: Some("roman".into()),
        }
    }

    fn carried(toggles: &[Toggle], query: &[(&str, &str)]) -> CarriedQuery {
        let q: HashMap<String, String> = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        CarriedQuery::of_toggles(toggles, &q)
    }

    fn inputs(own: Option<&str>) -> Vec<(String, String)> {
        let mut all = vec![
            ("unit".to_string(), "u1".to_string()),
            ("datei-notes".to_string(), "on".to_string()),
            ("datei-script".to_string(), "fraktur".to_string()),
        ];
        all.retain(|(k, _)| Some(k.as_str()) != own);
        all
    }

    fn render(toggles: &[Toggle], query: &[(&str, &str)], focus: &Focus) -> String {
        toggle_controls(toggles, &carried(toggles, query), "/u", &inputs, focus).into_string()
    }

    #[test]
    fn a_checkbox_is_checked_in_a_fieldset_with_the_label_as_legend() {
        let toggles = [notes()];
        let on = render(&toggles, &[("datei-notes", "on")], &Focus::default());
        assert!(on.contains("<fieldset><legend id=\"datei-toggle-notes-label\">Notes</legend>"));
        assert!(on.contains(
            "<input type=\"checkbox\" name=\"datei-notes\" value=\"on\" id=\"datei-toggle-notes\" checked onchange=\"this.form.requestSubmit()\">"
        ));
        assert!(on.contains("<label for=\"datei-toggle-notes\">Show notes</label>"));
        let off = render(&toggles, &[], &Focus::default());
        assert!(off.contains("id=\"datei-toggle-notes\" onchange=\"this.form.requestSubmit()\"><label"));
    }

    #[test]
    fn a_select_selects_the_current_option_under_a_label_for_its_id() {
        let html = render(&[script()], &[("datei-script", "fraktur")], &Focus::default());
        assert!(html.contains("<label for=\"datei-toggle-script\" id=\"datei-toggle-script-label\">Script</label>"));
        assert!(html.contains("<select name=\"datei-script\" id=\"datei-toggle-script\""));
        assert!(html.contains("<option value=\"fraktur\" selected>Fraktur</option>"));
        assert!(html.contains("<option value=\"roman\">Roman</option>"));
    }

    #[test]
    fn hidden_inputs_come_first_and_leave_out_the_controls_own_param() {
        let html = render(&[script()], &[], &Focus::default());
        let hidden = html.find("<input type=\"hidden\" name=\"unit\" value=\"u1\">").unwrap();
        assert!(html.contains("<input type=\"hidden\" name=\"datei-notes\" value=\"on\">"));
        assert_eq!(html.matches("name=\"datei-script\"").count(), 1);
        assert_eq!(html.matches("type=\"hidden\"").count(), 3);
        assert!(hidden < html.find("<select").unwrap());
        assert!(html.contains("<form class=\"datei-toggle\" method=\"get\" action=\"/u\">"));
    }

    #[test]
    fn the_control_submits_on_change_and_takes_the_focus_its_form_names() {
        let toggles = [script()];
        let plain = render(&toggles, &[], &Focus::default());
        assert!(plain.contains("<input type=\"hidden\" name=\"focus\" value=\"datei-toggle-script\">"));
        assert!(plain.contains(
            "<select name=\"datei-script\" id=\"datei-toggle-script\" onchange=\"this.form.requestSubmit()\">"
        ));
        let q = HashMap::from([("focus".to_string(), "datei-toggle-script".to_string())]);
        let focused = render(&toggles, &[], &Focus::from_query_map(&q));
        assert!(focused.contains("onchange=\"this.form.requestSubmit()\" autofocus>"));
    }

    #[test]
    fn the_wrapper_carries_defaults_and_states() {
        let toggles = [script(), notes()];
        let c = carried(&toggles, &[("datei-notes", "on")]);
        let wrapped = with_toggle_state(
            "div",
            &[("class", Some("edition")), ("data-ignore", None)],
            PreEscaped("<p>x</p>".to_string()),
            &c,
        );
        assert_eq!(
            wrapped.into_string(),
            "<div class=\"edition\" data-ignore data-datei-toggle-script=\"roman\" data-datei-toggle-notes=\"on\"><p>x</p></div>"
        );
    }

    #[test]
    fn test_with_toggle_state_underscore_toggle_name_is_stamped() {
        let mut toggle = notes();
        toggle.name = "show_notes".into();
        let toggles = [toggle];
        let c = carried(&toggles, &[]);
        let wrapped = with_toggle_state("div", &[], PreEscaped(String::new()), &c);
        assert_eq!(wrapped.into_string(), "<div data-datei-toggle-show_notes=\"off\"></div>");
    }

    #[test]
    fn a_view_without_toggles_wraps_exactly_like_a_plain_element() {
        let c = carried(&[], &[]);
        let wrapped = with_toggle_state("main", &[("id", Some("a\"b"))], PreEscaped("x".to_string()), &c);
        assert_eq!(wrapped.into_string(), "<main id=\"a&quot;b\">x</main>");
    }

    #[test]
    fn labels_are_escaped() {
        let mut toggle = script();
        toggle.label = "A <b> & c".into();
        toggle.options[0].label = "<i>".into();
        let html = render(&[toggle], &[], &Focus::default());
        assert!(html.contains("A &lt;b&gt; &amp; c"));
        assert!(html.contains("&lt;i&gt;"));
    }
}
