//! Text field tile: a label, a single-line `<input>`, and an optional hint,
//! wired together as one group. See
//! `docs/src/mosaic/component-api-conventions.md`.
//!
//! The label and hint live inside the tile because a bare input would leave the
//! caller repeating the field name on `id`, the label's `for` and
//! `aria-describedby`, where a mismatch is silent: the field still renders and
//! stops being announced correctly. `with_id` overrides the derived id for a
//! page rendering the same field name twice.
//!
//! The classes are `field-*` rather than `text-field-*` because the textarea and
//! the select share this shell. The label, hint and error are
//! [`FieldShell`](super::shell::FieldShell); see its module docs for why the
//! error region is rendered even when the field is valid.

use maud::{html, Markup, Render};

use super::shell::FieldShell;
use crate::builder::ComponentBuilder;

/// The `type` attribute values this tile renders. Arms are added when a screen
/// needs one, rather than mirroring the whole HTML input vocabulary up front.
#[derive(Clone, Copy, Debug, Default)]
pub enum InputType {
    #[default]
    Text,
    Email,
    /// A calendar date, `YYYY-MM-DD`. Gives the native picker, and on a phone
    /// the platform's own.
    ///
    /// Two things it cannot hold, both deliberate: a date of lesser precision
    /// (`2019`, `2019-07`) and a string that is not a date at all. Either
    /// renders as an **empty** control rather than as itself, so a field whose
    /// stored value is one of those has to be handled before it reaches here —
    /// see the caller's field registry.
    Date,
}

impl InputType {
    /// The `type` attribute value.
    pub fn as_str(self) -> &'static str {
        match self {
            InputType::Text => "text",
            InputType::Email => "email",
            InputType::Date => "date",
        }
    }
}

/// Builder for a labelled text input. Construct with [`text_field`].
#[must_use = "a builder renders nothing unless it is spliced into `html!` or `.build()` is called"]
pub struct TextFieldBuilder {
    name: String,
    label: Markup,
    label_hidden: bool,
    input_type: InputType,
    value: Option<String>,
    hint: Option<Markup>,
    outer_description: Option<String>,
    error: Option<Markup>,
    autocomplete: Option<String>,
    placeholder: Option<String>,
    lang: Option<String>,
    inputmode: Option<&'static str>,
    pattern: Option<String>,
    maxlength: Option<u32>,
    one_time_code: bool,
    list: Option<String>,
    required: bool,
    autofocus: bool,
    id: Option<String>,
    test_id: Option<String>,
}

/// Start a text field posting under `name`, labelled `label`.
///
/// `name` is both the submitted field name and — unless [`ComponentBuilder::with_id`]
/// overrides it — the `id` the label and hint point at.
pub fn text_field(name: impl Into<String>, label: impl Render) -> TextFieldBuilder {
    TextFieldBuilder {
        name: name.into(),
        label: label.render(),
        label_hidden: false,
        input_type: InputType::default(),
        value: None,
        hint: None,
        outer_description: None,
        error: None,
        autocomplete: None,
        placeholder: None,
        lang: None,
        inputmode: None,
        pattern: None,
        maxlength: None,
        one_time_code: false,
        list: None,
        required: false,
        autofocus: false,
        id: None,
        test_id: None,
    }
}

impl TextFieldBuilder {
    /// Keep the label for assistive technology but take it out of the layout, for
    /// a field already titled by what surrounds it, such as one entry in a list.
    /// The label is hidden, not omitted: a control with no accessible name is
    /// announced as just "edit text".
    pub fn label_hidden(mut self) -> Self {
        self.label_hidden = true;
        self
    }

    /// Set the input type (default `Text`).
    pub fn input_type(mut self, input_type: InputType) -> Self {
        self.input_type = input_type;
        self
    }

    /// Pre-fill the input, so a rejected form comes back holding what was typed.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Add help text below the input, announced with it via `aria-describedby`.
    pub fn hint(mut self, hint: impl Render) -> Self {
        self.hint = Some(hint.render());
        self
    }

    /// Also describe the input by the element `id` outside the field, read before the hint: the
    /// caller's note about this field's value, such as a reviewer's. The caller renders that
    /// element; naming one that does not exist is announced as nothing.
    pub fn described_by(mut self, id: impl Into<String>) -> Self {
        self.outer_description = Some(id.into());
        self
    }

    /// Mark the field invalid and say why.
    ///
    /// One method rather than a separate `.invalid()` flag and `.message()`:
    /// `aria-invalid` with no description says something is wrong and not what,
    /// and a message with no `aria-invalid` leaves the field announcing as
    /// valid. The message lands in `aria-describedby`, so it is read out with
    /// the input rather than only being visible.
    pub fn error(mut self, message: impl Render) -> Self {
        self.error = Some(message.render());
        self
    }

    /// Set the `autocomplete` token — what the browser may fill in here.
    ///
    /// A caller-set knob rather than a semantic method, because only the caller
    /// knows what the field collects: `"email"` on a sign-in address invites
    /// autofill, `"off"` on an administrator entering somebody else's address
    /// refuses it.
    pub fn autocomplete(mut self, token: impl Into<String>) -> Self {
        self.autocomplete = Some(token.into());
        self
    }

    /// Show a greyed example of the expected format while the input is empty.
    ///
    /// Always in addition to a [`hint`](Self::hint), never instead of one: a placeholder
    /// disappears on typing and is low-contrast.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// Declare the language of the value, as a BCP 47 tag. An empty tag renders no attribute,
    /// because `lang=""` means "language unknown" rather than "not set".
    pub fn lang(mut self, lang: impl Into<String>) -> Self {
        self.lang = Some(lang.into()).filter(|lang| !lang.is_empty());
        self
    }

    /// Point the input at a `<datalist>` by id, so the browser offers its
    /// options as suggestions.
    ///
    /// By id rather than by options, so a list worth sharing is rendered once on
    /// the page instead of per control. With no JavaScript, or in a browser
    /// without `datalist`, the input stays an ordinary text field and the
    /// attribute is inert; either way the browser does not restrict what may be
    /// typed, so whatever accepts the value still has to validate it.
    pub fn list(mut self, id: impl Into<String>) -> Self {
        self.list = Some(id.into());
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    /// Configure the field as a numeric one-time code of `digits` digits.
    ///
    /// One intent method rather than four knobs, because the four only work
    /// together: `autocomplete="one-time-code"` lets a phone offer the code from
    /// a message, `inputmode="numeric"` raises a number keypad, and the pattern
    /// and length stop a wrong-length entry before it is posted. Setting three
    /// of the four is a field that looks right and autofills nothing.
    pub fn one_time_code(mut self, digits: u32) -> Self {
        self.autocomplete = Some("one-time-code".to_string());
        self.inputmode = Some("numeric");
        self.pattern = Some(format!("[0-9]{{{digits}}}"));
        self.maxlength = Some(digits);
        self.one_time_code = true;
        self
    }

    /// Configure the field as a four-digit year.
    ///
    /// One intent method rather than three knobs, on the `one_time_code`
    /// precedent. Deliberately not `type="number"`: a spinner changes the value
    /// on a stray scroll-wheel or arrow key while the field has focus, and its
    /// thousands separator and step semantics are wrong for a year in several
    /// locales.
    pub fn year(mut self) -> Self {
        self.inputmode = Some("numeric");
        self.pattern = Some("[0-9]{4}".to_string());
        self.maxlength = Some(4);
        self
    }

    fn resolved_id(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.name)
    }

    fn markup(&self) -> Markup {
        let id = self.resolved_id();
        let shell = FieldShell {
            id,
            label: &self.label,
            hint: self.hint.as_ref(),
            error: self.error.as_ref(),
            label_hidden: self.label_hidden,
            counter: None,
            outer_description: self.outer_description.as_deref(),
        };
        let described_by = shell.described_by();
        let class = if self.one_time_code {
            "field-input field-input-code"
        } else {
            "field-input"
        };
        let control = html! {
            input
                class=(class)
                id=(id)
                name=(self.name)
                type=(self.input_type.as_str())
                value=[self.value.as_deref()]
                autocomplete=[self.autocomplete.as_deref()]
                placeholder=[self.placeholder.as_deref()]
                lang=[self.lang.as_deref()]
                inputmode=[self.inputmode]
                pattern=[self.pattern.as_deref()]
                maxlength=[self.maxlength]
                list=[self.list.as_deref()]
                aria-describedby=[described_by.as_deref()]
                aria-invalid=[shell.aria_invalid()]
                data-testid=[self.test_id.as_deref()]
                required[self.required]
                autofocus[self.autofocus];
        };
        shell.render(control)
    }
}

impl ComponentBuilder for TextFieldBuilder {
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

impl Render for TextFieldBuilder {
    fn render(&self) -> Markup {
        self.markup()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_type_mapping() {
        assert_eq!(InputType::Text.as_str(), "text");
        assert_eq!(InputType::Email.as_str(), "email");
        assert_eq!(InputType::Date.as_str(), "date");
    }

    #[test]
    fn the_label_points_at_the_input_it_labels() {
        let out = text_field("email", "Email address").build().into_string();
        assert!(
            out.contains(r#"<label class="field-label" for="email">Email address</label>"#),
            "{out}"
        );
        assert!(out.contains(r#"id="email""#), "{out}");
        assert!(out.contains(r#"name="email""#), "{out}");
    }

    #[test]
    fn a_hidden_label_still_names_the_input_but_leaves_the_layout() {
        let out = text_field("keywords.r0", "Keyword 1").label_hidden().build().into_string();
        assert!(
            out.contains(r#"<label class="field-label sr-only" for="keywords.r0">Keyword 1</label>"#),
            "{out}"
        );
        let shown = text_field("keywords.r0", "Keyword 1").build().into_string();
        assert!(!shown.contains("sr-only"), "{shown}");
    }

    #[test]
    fn a_hint_is_announced_with_the_input_rather_than_orphaned() {
        let out = text_field("shortcodes", "Project shortcodes")
            .hint("Separated by commas.")
            .build()
            .into_string();
        assert!(out.contains(r#"aria-describedby="shortcodes-hint""#), "{out}");
        assert!(out.contains(r#"id="shortcodes-hint""#), "{out}");
        assert!(out.contains("Separated by commas."), "{out}");
    }

    #[test]
    fn an_outer_description_is_named_first() {
        let out = text_field("name", "Name")
            .hint("As published.")
            .described_by("name-review")
            .build()
            .into_string();
        assert!(out.contains(r#"aria-describedby="name-review name-hint""#), "{out}");
    }

    #[test]
    fn no_hint_means_no_describedby_pointing_at_nothing() {
        let out = text_field("name", "Name").build().into_string();
        assert!(!out.contains("aria-describedby"), "{out}");
        assert!(!out.contains("field-hint"), "{out}");
    }

    #[test]
    fn an_explicit_id_moves_the_label_and_hint_with_it() {
        // Two forms on one page would otherwise collide on the derived id, and
        // a duplicate id silently mislabels one of them.
        let out = text_field("email", "Email address")
            .with_id("invite-email")
            .hint("Where the invitation goes.")
            .build()
            .into_string();
        assert!(out.contains(r#"for="invite-email""#), "{out}");
        assert!(out.contains(r#"id="invite-email""#), "{out}");
        assert!(out.contains(r#"aria-describedby="invite-email-hint""#), "{out}");
        assert!(out.contains(r#"id="invite-email-hint""#), "{out}");
        // The submitted name is unchanged — only the id moved.
        assert!(out.contains(r#"name="email""#), "{out}");
    }

    #[test]
    fn one_time_code_sets_all_four_attributes_together() {
        let out = text_field("code", "Six-digit code").one_time_code(6).build().into_string();
        assert!(out.contains(r#"autocomplete="one-time-code""#), "{out}");
        assert!(out.contains(r#"inputmode="numeric""#), "{out}");
        assert!(out.contains(r#"pattern="[0-9]{6}""#), "{out}");
        assert!(out.contains(r#"maxlength="6""#), "{out}");
    }

    #[test]
    fn only_a_one_time_code_field_carries_the_code_class() {
        let code = text_field("code", "Code").one_time_code(6).build().into_string();
        assert!(code.contains(r#"class="field-input field-input-code""#), "{code}");
        let plain = text_field("name", "Name").build().into_string();
        assert!(plain.contains(r#"class="field-input""#), "{plain}");
        assert!(!plain.contains("field-input-code"), "{plain}");
    }

    #[test]
    fn an_error_marks_the_input_invalid_and_describes_it_by_the_message() {
        let out = text_field("shortcodes", "Project shortcodes")
            .error("\"nope!\" is not a project shortcode.")
            .build()
            .into_string();
        assert!(out.contains(r#"aria-invalid="true""#), "{out}");
        assert!(out.contains(r#"aria-describedby="shortcodes-error""#), "{out}");
        assert!(out.contains(r#"id="shortcodes-error""#), "{out}");
        assert!(out.contains("is not a project shortcode."), "{out}");
    }

    #[test]
    fn a_hint_and_an_error_are_both_announced_with_the_input() {
        // A rejected field keeps its hint — the reader needs the rule as well as
        // the complaint — so the description has to name both regions.
        let out = text_field("shortcodes", "Project shortcodes")
            .hint("Separated by commas.")
            .error("\"nope!\" is not a project shortcode.")
            .build()
            .into_string();
        assert!(out.contains(r#"aria-describedby="shortcodes-hint shortcodes-error""#), "{out}");
    }

    #[test]
    fn the_error_region_is_rendered_empty_when_valid_so_a_live_update_announces() {
        let out = text_field("name", "Name").build().into_string();
        assert!(
            out.contains(r#"<p class="field-error" id="name-error" aria-live="polite"></p>"#),
            "{out}"
        );
        // Empty, so nothing describes the field and nothing claims it is invalid.
        assert!(!out.contains("aria-describedby"), "{out}");
        assert!(!out.contains("aria-invalid"), "{out}");
    }

    #[test]
    fn an_explicit_id_moves_the_error_region_with_the_label_and_hint() {
        // Two forms on one page share a field name; a duplicate id would point
        // one field's description at the other field's error.
        let out = text_field("email", "Email address")
            .with_id("invite-email")
            .error("Enter a valid email address.")
            .build()
            .into_string();
        assert!(out.contains(r#"id="invite-email-error""#), "{out}");
        assert!(out.contains(r#"aria-describedby="invite-email-error""#), "{out}");
    }

    #[test]
    fn an_error_message_accepts_markup() {
        let message = html! {
            "See the "
            a href="/help" { "shortcode rules" }
            "."
        };
        let out = text_field("shortcodes", "Codes").error(message).build().into_string();
        assert!(out.contains(r#"<a href="/help">shortcode rules</a>"#), "{out}");
    }

    #[test]
    fn a_date_field_renders_the_native_date_control() {
        let out = text_field("startDate", "Start date")
            .input_type(InputType::Date)
            .value("2016-08-01")
            .build()
            .into_string();
        assert!(out.contains(r#"type="date""#), "{out}");
        assert!(out.contains(r#"value="2016-08-01""#), "{out}");
    }

    #[test]
    fn year_sets_all_three_attributes_together() {
        let out = text_field("dataPublicationYear", "Data publication year")
            .year()
            .build()
            .into_string();
        assert!(out.contains(r#"inputmode="numeric""#), "{out}");
        assert!(out.contains(r#"pattern="[0-9]{4}""#), "{out}");
        assert!(out.contains(r#"maxlength="4""#), "{out}");
    }

    #[test]
    fn a_year_is_a_text_field_not_a_number_spinner() {
        let out = text_field("dataPublicationYear", "Year").year().build().into_string();
        assert!(out.contains(r#"type="text""#), "{out}");
        assert!(!out.contains(r#"type="number""#), "{out}");
    }

    #[test]
    fn a_value_comes_back_so_a_rejected_form_keeps_what_was_typed() {
        let out = text_field("shortcodes", "Project shortcodes")
            .value("0801, nope!")
            .build()
            .into_string();
        assert!(out.contains(r#"value="0801, nope!""#), "{out}");
    }

    #[test]
    fn required_and_autofocus_render_as_boolean_attributes() {
        let out = text_field("email", "Email address")
            .required()
            .autofocus()
            .build()
            .into_string();
        assert!(out.contains("required"), "{out}");
        assert!(out.contains("autofocus"), "{out}");
    }

    #[test]
    fn omits_optional_attributes_when_unset() {
        let out = text_field("name", "Name").build().into_string();
        assert!(!out.contains("value="), "{out}");
        assert!(!out.contains("autocomplete="), "{out}");
        assert!(!out.contains("inputmode="), "{out}");
        assert!(!out.contains("pattern="), "{out}");
        assert!(!out.contains("maxlength="), "{out}");
        assert!(!out.contains("required"), "{out}");
        assert!(!out.contains("autofocus"), "{out}");
        assert!(!out.contains("data-testid="), "{out}");
    }

    #[test]
    fn placeholder_and_lang_land_on_the_input_and_are_absent_unless_set() {
        let out = text_field("title", "Title")
            .placeholder("e.g. Letters 1900")
            .lang("de")
            .build()
            .into_string();
        let input = &out[out.find("<input").expect("input missing")..];
        let input = &input[..input.find('>').expect("input closed")];
        assert!(input.contains(r#"placeholder="e.g. Letters 1900""#), "{out}");
        assert!(input.contains(r#"lang="de""#), "{out}");

        let plain = text_field("title", "Title").build().into_string();
        assert!(!plain.contains("placeholder="), "{plain}");
        assert!(!plain.contains("lang="), "{plain}");
    }

    #[test]
    fn an_empty_lang_renders_no_attribute_since_it_would_mean_unknown_language() {
        let out = text_field("title", "Title").lang("").build().into_string();
        assert!(!out.contains("lang="), "{out}");
    }

    #[test]
    fn a_suggestion_list_is_referenced_by_id_and_is_absent_unless_asked_for() {
        let plain = text_field("contributor", "Contributor").build().into_string();
        assert!(!plain.contains("list="), "{plain}");

        let out = text_field("contributor", "Contributor")
            .list("agent-suggestions")
            .build()
            .into_string();
        assert!(out.contains(r#"list="agent-suggestions""#), "{out}");
        assert!(out.contains(r#"type="text""#), "{out}");
    }

    #[test]
    fn autocomplete_off_is_as_expressible_as_a_token() {
        let out = text_field("email", "Email address")
            .input_type(InputType::Email)
            .autocomplete("off")
            .build()
            .into_string();
        assert!(out.contains(r#"type="email""#), "{out}");
        assert!(out.contains(r#"autocomplete="off""#), "{out}");
    }

    #[test]
    fn label_and_hint_accept_markup() {
        let hint = html! {
            "For example "
            code { "0801" }
            "."
        };
        let out = text_field(
            "shortcodes",
            html! {
                span { "Codes" }
            },
        )
        .hint(hint)
        .build()
        .into_string();
        assert!(out.contains("<span>Codes</span>"), "{out}");
        assert!(out.contains("<code>0801</code>"), "{out}");
    }

    #[test]
    fn test_id_lands_on_the_input_not_the_wrapper() {
        let out = text_field("name", "Name").with_test_id("name-input").build().into_string();
        let testid_at = out.find("data-testid").expect("test id missing");
        let input_at = out.find("<input").expect("input missing");
        assert!(input_at < testid_at, "{out}");
    }

    #[test]
    fn renders_identically_whether_spliced_or_built() {
        let built = text_field("name", "Name").required().build().into_string();
        let spliced = html! {
            (text_field("name", "Name").required())
        }
        .into_string();
        assert_eq!(built, spliced);
    }
}
