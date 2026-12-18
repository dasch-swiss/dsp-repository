//! Radio group tile: a legend, one radio per choice, and an optional hint and
//! error — a field with exactly one value, chosen from a short visible list.
//!
//! See `docs/src/mosaic/component-api-conventions.md`.
//!
//! ## When this rather than a select
//!
//! A [`select`](super::select) hides its choices until opened, which suits a
//! closed list nobody needs to compare. A radio group shows all of them at once,
//! which is what a *discriminant* wants: a chooser that changes which fields
//! below it apply needs the reader to see the alternatives to understand the
//! question. Keep the list short; a long one is a select.
//!
//! ## A radio group cannot be returned to unset
//!
//! Once a radio in a group is checked, no interaction unchecks it — that is the
//! control's behaviour, not an omission. So a radio group is for a field that
//! always has a value. For one that may be unset, either give it an explicit
//! "none" choice or use a select with a placeholder.

use maud::{html, Markup, Render};

use super::choice::{choice_controls, push_choice, Choice, ChoiceKind};
use super::shell::{group_shell, FieldShell};
use crate::builder::ComponentBuilder;

/// Builder for a labelled set of radios. Construct with [`radio_group`].
#[must_use = "a builder renders nothing unless it is spliced into `html!` or `.build()` is called"]
pub struct RadioGroupBuilder {
    name: String,
    legend: Markup,
    choices: Vec<Choice>,
    selected: Option<String>,
    inline: bool,
    segmented: bool,
    legend_hidden: bool,
    hint: Option<Markup>,
    outer_description: Option<String>,
    error: Option<Markup>,
    id: Option<String>,
    test_id: Option<String>,
}

/// Start a radio group posting under `name`, named by `legend`.
pub fn radio_group(name: impl Into<String>, legend: impl Render) -> RadioGroupBuilder {
    RadioGroupBuilder {
        name: name.into(),
        legend: legend.render(),
        choices: Vec::new(),
        selected: None,
        inline: false,
        segmented: false,
        legend_hidden: false,
        hint: None,
        outer_description: None,
        error: None,
        id: None,
        test_id: None,
    }
}

impl RadioGroupBuilder {
    /// Add a choice, in the order it should appear.
    pub fn option(mut self, value: impl Into<String>, label: impl Render) -> Self {
        push_choice(&mut self.choices, value, label);
        self
    }

    /// Add every choice from an iterator of `(value, label)` pairs.
    pub fn options<V, L>(mut self, choices: impl IntoIterator<Item = (V, L)>) -> Self
    where
        V: Into<String>,
        L: Render,
    {
        for (value, label) in choices {
            self = self.option(value, label);
        }
        self
    }

    /// Mark the current value. A value matching no choice checks nothing.
    pub fn selected(mut self, value: impl Into<String>) -> Self {
        self.selected = Some(value.into());
        self
    }

    /// Add help text below the group, announced with it via `aria-describedby`.
    pub fn hint(mut self, hint: impl Render) -> Self {
        self.hint = Some(hint.render());
        self
    }

    /// Also describe the group by the element `id` outside the field, read before the hint: the
    /// caller's note about this field's value, such as a reviewer's. The caller renders that
    /// element; naming one that does not exist is announced as nothing.
    pub fn described_by(mut self, id: impl Into<String>) -> Self {
        self.outer_description = Some(id.into());
        self
    }

    /// Mark the group invalid and say why.
    pub fn error(mut self, message: impl Render) -> Self {
        self.error = Some(message.render());
        self
    }

    /// Lay the choices out in a row rather than a column.
    ///
    /// For a two- or three-way discriminant, where a row reads as one question
    /// with alternatives and a column reads as a list of unrelated settings.
    pub fn inline(mut self) -> Self {
        self.inline = true;
        self
    }

    /// Render the choices as one segmented control, the checked choice filled and
    /// marked with a check glyph that stays out of its accessible name. Every choice
    /// reserves the glyph's width, so checking one does not move the others.
    ///
    /// The radios stay real and full size, transparent over their segment, so the
    /// group posts like any radio group and a click lands on the input itself.
    /// For a short, decision-like choice whose labels are a word or two. Takes
    /// precedence over [`Self::inline`].
    pub fn segmented(mut self) -> Self {
        self.segmented = true;
        self
    }

    /// Keep the legend for assistive technology only, where a visible heading
    /// beside the group already says what it decides.
    pub fn legend_hidden(mut self) -> Self {
        self.legend_hidden = true;
        self
    }

    fn resolved_id(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.name)
    }

    fn markup(&self) -> Markup {
        let id = self.resolved_id();
        let controls = choice_controls(ChoiceKind::Radio, id, &self.name, &self.choices, |value| {
            self.selected.as_deref() == Some(value)
        });
        let layout = match (self.segmented, self.inline) {
            (true, _) => "field-choices field-choices-segmented",
            (false, true) => "field-choices field-choices-inline",
            (false, false) => "field-choices",
        };
        let controls = html! {
            div class=(layout) data-testid=[self.test_id.as_deref()] { (controls) }
        };
        let shell = FieldShell {
            id,
            label: &self.legend,
            hint: self.hint.as_ref(),
            counter: None,
            error: self.error.as_ref(),
            label_hidden: self.legend_hidden,
            outer_description: self.outer_description.as_deref(),
        };
        group_shell(&shell, controls)
    }
}

impl ComponentBuilder for RadioGroupBuilder {
    fn id_mut(&mut self) -> &mut Option<String> {
        &mut self.id
    }

    fn test_id_mut(&mut self) -> &mut Option<String> {
        &mut self.test_id
    }

    fn build(self) -> Markup {
        self.markup()
    }
}

impl Render for RadioGroupBuilder {
    fn render(&self) -> Markup {
        self.markup()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant() -> RadioGroupBuilder {
        radio_group("temporalCoverage.k1.kind", "How is this period recorded?")
            .option("reference", "An authority reference")
            .option("text", "Free text, per language")
    }

    #[test]
    fn the_group_is_named_by_a_legend_and_each_choice_by_its_own_label() {
        let out = variant().build().into_string();
        assert!(
            out.contains(r#"<legend class="field-label">How is this period recorded?</legend>"#),
            "{out}"
        );
        assert!(out.contains(r#"for="temporalCoverage.k1.kind-0""#), "{out}");
        assert!(out.contains(r#"for="temporalCoverage.k1.kind-1""#), "{out}");
    }

    #[test]
    fn every_choice_shares_the_name_which_is_what_makes_them_one_group() {
        // Radios only exclude each other when they share a name. Distinct names
        // render as radios and behave as independent toggles.
        let out = variant().build().into_string();
        assert_eq!(out.matches(r#"name="temporalCoverage.k1.kind""#).count(), 2, "{out}");
        assert_eq!(out.matches(r#"type="radio""#).count(), 2, "{out}");
    }

    #[test]
    fn the_selected_value_is_the_checked_one() {
        let out = variant().selected("text").build().into_string();
        assert!(out.contains(r#"value="text" checked"#), "{out}");
        assert!(out.contains(r#"value="reference""#), "{out}");
        assert!(!out.contains(r#"value="reference" checked"#), "{out}");
    }

    #[test]
    fn a_selected_value_that_is_not_on_offer_checks_nothing() {
        let out = variant().selected("grants").build().into_string();
        assert_eq!(out.matches("<input").count(), 2, "{out}");
        assert!(!out.contains("checked"), "{out}");
    }

    #[test]
    fn an_outer_description_describes_the_fieldset() {
        let out = radio_group("status", "Status")
            .options([("Ongoing", "Ongoing")])
            .described_by("status-review")
            .build()
            .into_string();
        assert!(
            out.contains(r#"<fieldset class="field field-group" id="status" aria-describedby="status-review""#),
            "{out}"
        );
    }

    #[test]
    fn an_error_is_described_by_the_fieldset_not_repeated_on_every_control() {
        let out = variant()
            .hint("Changes which fields below apply.")
            .error("Choose how the period is recorded.")
            .build()
            .into_string();
        assert!(out.contains("-hint temporalCoverage.k1.kind-error\""), "{out}");
        assert!(!out.contains("aria-invalid"), "{out}");
        assert!(out.contains(r#"data-invalid="true""#), "{out}");
        assert_eq!(out.matches("Choose how the period is recorded.").count(), 1, "{out}");
    }

    #[test]
    fn inline_lays_the_choices_out_in_a_row() {
        let column = variant().build().into_string();
        let row = variant().inline().build().into_string();
        assert!(!column.contains("field-choices-inline"), "{column}");
        assert!(row.contains("field-choices-inline"), "{row}");
    }

    #[test]
    fn segmented_keeps_one_real_radio_per_choice_under_the_group_name() {
        let out = variant().segmented().selected("text").build().into_string();
        assert!(out.contains("field-choices-segmented"), "{out}");
        assert_eq!(out.matches(r#"type="radio""#).count(), 2, "{out}");
        assert!(out.contains(r#"value="text" checked"#), "{out}");
    }

    #[test]
    fn segmented_marks_the_checked_choice_with_a_glyph_kept_out_of_its_name() {
        // The glyph is generated content, so the markup holds the label alone.
        let out = variant().segmented().selected("text").build().into_string();
        assert!(
            out.contains(r#"<span class="field-choice-label">Free text, per language</span>"#),
            "{out}"
        );
        assert!(!out.contains('✓'), "{out}");
        let css = include_str!("../choice.css");
        assert!(css.contains(r#"content: "✓" / "";"#), "the glyph's empty alternative text");
        assert!(
            css.contains(".field-choice:has(:checked) .field-choice-label::before"),
            "the checked choice's glyph rule"
        );
    }

    #[test]
    fn a_hidden_legend_still_names_the_group() {
        let out = variant().legend_hidden().build().into_string();
        assert!(
            out.contains(r#"<legend class="field-label sr-only">How is this period recorded?</legend>"#),
            "{out}"
        );
    }

    #[test]
    fn an_explicit_id_moves_the_choice_ids_with_it() {
        let out = variant().with_id("coverage-kind").build().into_string();
        assert!(out.contains(r#"for="coverage-kind-0""#), "{out}");
        assert!(out.contains(r#"id="coverage-kind-error""#), "{out}");
        assert!(out.contains(r#"name="temporalCoverage.k1.kind""#), "{out}");
    }

    #[test]
    fn renders_identically_whether_spliced_or_built() {
        let built = variant().selected("text").build().into_string();
        let spliced = html! {
            (variant().selected("text"))
        }
        .into_string();
        assert_eq!(built, spliced);
    }
}
