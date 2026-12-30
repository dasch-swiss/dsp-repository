//! Typed builders for Datastar expressions (`@get(...)`, `@post(...)`, [`page_keys`]).
//!
//! Attribute names (`data-on:click`, ...) stay Maud literals, since Maud takes
//! only literal tokens as attribute names, checked by
//! `.github/scripts/check-datastar-attributes.sh`; this crate types only the
//! expression that is the attribute's value.
//!
//! The builders implement [`std::fmt::Display`] and emit raw text.
//! They do not implement `maud::Render` and do not escape HTML: Maud escapes
//! the splice. Signal and JS expressions are deliberately not typed: every
//! piece of JavaScript a builder takes is a `&'static str`, so no runtime
//! value can reach the expression outside an encoded path. [`plain_click`] is
//! the exception: it wraps an expression its caller has built.

use std::fmt;

/// Start a `@get(...)` action for `path`.
pub fn get(path: impl Into<String>) -> Get {
    Get {
        path: path.into(),
        tail_js: None,
        retry_never: false,
        form: false,
        form_id: None,
        guard: None,
        before: None,
    }
}

/// Start a `@post(...)` action for `path`.
pub fn post(path: impl Into<String>) -> Post {
    Post { path: path.into(), submitter_first: false, form: false }
}

/// A `@get(...)` action. Created by [`get`].
#[derive(Debug, Clone)]
pub struct Get {
    path: String,
    tail_js: Option<&'static str>,
    retry_never: bool,
    form: bool,
    form_id: Option<&'static str>,
    guard: Option<&'static str>,
    before: Option<&'static str>,
}

impl Get {
    /// Appends a JS expression to the path: `'path' + <expr>`.
    ///
    /// The expression is emitted verbatim and is not encoded, so it is a
    /// `&'static str`: no runtime value can reach it.
    pub fn plus_js(mut self, expr: &'static str) -> Self {
        self.tail_js = Some(expr);
        self
    }

    /// Adds `{retry: 'never', retryMaxCount: 0}`.
    ///
    /// The two keys are emitted together: the vendored Datastar stops on
    /// either, so a request is not retried whichever of them a bundle honours
    /// for network failures (DEV-7366).
    pub fn retry_never(mut self) -> Self {
        self.retry_never = true;
        self
    }

    /// Adds `contentType: 'form'`: Datastar sends the closest form's fields, which for a GET
    /// go into the query string.
    pub fn form(mut self) -> Self {
        self.form = true;
        self
    }

    /// [`Get::form`] for a control that stands outside its form's element and belongs to it
    /// through its `form` attribute: names the form by its `id`.
    pub fn form_with_id(mut self, id: &'static str) -> Self {
        self.form = true;
        self.form_id = Some(id);
        self
    }

    /// Runs the action only when the JS expression `guard` is truthy:
    /// `guard && (@get(...))`.
    pub fn when(mut self, guard: &'static str) -> Self {
        self.guard = Some(guard);
        self
    }

    /// Evaluates the JS expression `before` first: `(before, @get(...))`.
    pub fn after(mut self, before: &'static str) -> Self {
        self.before = Some(before);
        self
    }
}

impl fmt::Display for Get {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let grouped = self.guard.is_some() || self.before.is_some();
        if let Some(guard) = self.guard {
            write!(f, "{guard} && ")?;
        }
        if grouped {
            f.write_str("(")?;
        }
        if let Some(before) = self.before {
            write!(f, "{before}, ")?;
        }
        write!(f, "@get('")?;
        write_encoded_path(f, &self.path)?;
        f.write_str("'")?;
        if let Some(tail) = &self.tail_js {
            write!(f, " + {tail}")?;
        }
        let mut options = Vec::new();
        if self.form {
            options.push("contentType: 'form'".to_owned());
        }
        if let Some(id) = self.form_id {
            options.push(format!("selector: '#{id}'"));
        }
        if self.retry_never {
            options.push("retry: 'never', retryMaxCount: 0".to_owned());
        }
        if !options.is_empty() {
            write!(f, ", {{{}}}", options.join(", "))?;
        }
        f.write_str(")")?;
        if grouped {
            f.write_str(")")?;
        }
        Ok(())
    }
}

/// The `data-on:click` (never `__prevent`) of a link that changes the page in place: runs
/// `action`, one JS expression, for a plain primary click and leaves any other to the browser.
pub fn plain_click(action: impl fmt::Display) -> PlainClick {
    PlainClick { action: action.to_string() }
}

/// The expression [`plain_click`] builds.
#[derive(Debug, Clone)]
pub struct PlainClick {
    action: String,
}

impl fmt::Display for PlainClick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "evt.button === 0 && !evt.shiftKey && !evt.ctrlKey && !evt.altKey && !evt.metaKey \
             && (evt.preventDefault(), {})",
            self.action
        )
    }
}

/// Submits the control's form natively, naming the control (`el.id`) as the
/// form's `focus` field for the page it leads to. The form holds a disabled
/// hidden `input[name=focus]`, enabled only for this submit, so a submit by
/// any other control does not carry it.
pub fn submit_naming_focus() -> SubmitNamingFocus {
    SubmitNamingFocus { guard: None }
}

/// The expression [`submit_naming_focus`] builds. No request leaves through
/// Datastar: the browser navigates to the form's `action`.
#[derive(Debug, Clone)]
pub struct SubmitNamingFocus {
    guard: Option<&'static str>,
}

impl SubmitNamingFocus {
    /// Submits only when the JS expression `guard` is truthy.
    pub fn when(mut self, guard: &'static str) -> Self {
        self.guard = Some(guard);
        self
    }
}

impl fmt::Display for SubmitNamingFocus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(guard) = self.guard {
            write!(f, "{guard} && ")?;
        }
        f.write_str(
            "(el.form.querySelector('input[name=focus]').value = el.id, \
             el.form.querySelector('input[name=focus]').disabled = false, \
             el.form.requestSubmit(), \
             el.form.querySelector('input[name=focus]').disabled = true)",
        )
    }
}

/// A `@post(...)` action. Created by [`post`].
#[derive(Debug, Clone)]
pub struct Post {
    path: String,
    submitter_first: bool,
    form: bool,
}

impl Post {
    /// Prefers the submitter's `formaction` over the path:
    /// `evt.submitter?.formAction || 'path'`.
    ///
    /// Datastar prevents the form's default submit, which drops the
    /// submitter's URL; this keeps a submit button's `formaction` in effect.
    pub fn submitter_first(mut self) -> Self {
        self.submitter_first = true;
        self
    }

    /// Adds `{contentType: 'form'}`.
    pub fn form(mut self) -> Self {
        self.form = true;
        self
    }
}

impl fmt::Display for Post {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("@post(")?;
        if self.submitter_first {
            f.write_str("evt.submitter?.formAction || ")?;
        }
        f.write_str("'")?;
        write_encoded_path(f, &self.path)?;
        f.write_str("'")?;
        if self.form {
            f.write_str(", {contentType: 'form'}")?;
        }
        f.write_str(")")
    }
}

/// What a click on the link an arrow key stands for does.
#[derive(Debug, Clone)]
pub enum PageTurn {
    Navigate(String),
    Fetch(Get),
}

impl fmt::Display for PageTurn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageTurn::Navigate(url) => {
                f.write_str("location.assign('")?;
                write_encoded_path(f, url)?;
                f.write_str("')")
            }
            PageTurn::Fetch(get) => get.fmt(f),
        }
    }
}

/// The `data-on:keydown` (never `__window`) of the region being read, which must be able to
/// hold focus. A part of it that uses the arrows itself carries [`keep_arrow_keys`].
pub fn page_keys(prev: Option<PageTurn>, next: Option<PageTurn>) -> Option<PageKeys> {
    (prev.is_some() || next.is_some()).then_some(PageKeys { prev, next, only_when_focused: false })
}

/// The expression [`page_keys`] builds.
#[derive(Debug, Clone)]
pub struct PageKeys {
    prev: Option<PageTurn>,
    next: Option<PageTurn>,
    only_when_focused: bool,
}

impl PageKeys {
    /// Acts only while the region itself holds focus, not something in it. For a region that is
    /// a Tab stop; one the reader cannot Tab to would lose its keys.
    pub fn only_when_focused(mut self) -> Self {
        self.only_when_focused = true;
        self
    }
}

impl fmt::Display for PageKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.only_when_focused {
            f.write_str("evt.target === el && ")?;
        }
        f.write_str(
            "!evt.repeat && !evt.defaultPrevented \
             && !evt.shiftKey && !evt.ctrlKey && !evt.altKey && !evt.metaKey && (",
        )?;
        let turns = [
            ("ArrowLeft", "n.scrollLeft", &self.prev),
            ("ArrowRight", "n.scrollWidth - n.clientWidth - n.scrollLeft", &self.next),
        ];
        let bound = turns
            .into_iter()
            .filter_map(|(key, room, turn)| Some((key, room, turn.as_ref()?)));
        for (i, (key, room, turn)) in bound.enumerate() {
            if i > 0 {
                f.write_str(" || ")?;
            }
            write!(
                f,
                "evt.key === '{key}' \
                 && !evt.composedPath().some(n => {room} >= 1 \
                 && ['auto', 'scroll'].includes(getComputedStyle(n).overflowX)) \
                 && (evt.preventDefault(), {turn})"
            )?;
        }
        f.write_str(")")
    }
}

/// The `data-on:keydown` of a part of a [`page_keys`] region that uses the arrow keys itself.
pub fn keep_arrow_keys() -> &'static str {
    "(evt.key === 'ArrowLeft' || evt.key === 'ArrowRight') && evt.stopPropagation()"
}

/// Percent-encodes the characters that would end or alter a single-quoted JS
/// string literal: `'`, `` ` ``, `\` and a line break (`\n`, `\r`), which
/// such a literal cannot hold. Everything else passes through.
fn write_encoded_path(f: &mut fmt::Formatter<'_>, path: &str) -> fmt::Result {
    for ch in path.chars() {
        match ch {
            '\'' => f.write_str("%27")?,
            '`' => f.write_str("%60")?,
            '\\' => f.write_str("%5C")?,
            '\n' => f.write_str("%0A")?,
            '\r' => f.write_str("%0D")?,
            _ => fmt::Write::write_char(f, ch)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_plain() {
        assert_eq!(get("/x").to_string(), "@get('/x')");
    }

    #[test]
    fn get_retry_never() {
        assert_eq!(
            get("/x").retry_never().to_string(),
            "@get('/x', {retry: 'never', retryMaxCount: 0})"
        );
    }

    #[test]
    fn get_plus_js() {
        assert_eq!(
            get("/x").plus_js("encodeURIComponent(evt.target.value)").to_string(),
            "@get('/x' + encodeURIComponent(evt.target.value))"
        );
    }

    #[test]
    fn get_form() {
        assert_eq!(get("/x").form().to_string(), "@get('/x', {contentType: 'form'})");
    }

    #[test]
    fn get_form_with_id_names_the_form() {
        assert_eq!(
            get("/x").form_with_id("filters").to_string(),
            "@get('/x', {contentType: 'form', selector: '#filters'})"
        );
    }

    #[test]
    fn get_form_and_retry_never_share_one_options_object_in_either_order() {
        let expected = "@get('/dpe/projects/results', {contentType: 'form', retry: 'never', retryMaxCount: 0})";
        assert_eq!(get("/dpe/projects/results").form().retry_never().to_string(), expected);
        assert_eq!(get("/dpe/projects/results").retry_never().form().to_string(), expected);
    }

    #[test]
    fn post_form() {
        assert_eq!(post("/x").form().to_string(), "@post('/x', {contentType: 'form'})");
    }

    #[test]
    fn post_submitter_first_form() {
        assert_eq!(
            post("/x").submitter_first().form().to_string(),
            "@post(evt.submitter?.formAction || '/x', {contentType: 'form'})"
        );
    }

    #[test]
    fn path_encodes_only_the_js_string_breakout_characters() {
        assert_eq!(get("/a'b`c\\d").to_string(), "@get('/a%27b%60c%5Cd')");
        assert_eq!(post("/a'b").to_string(), "@post('/a%27b')");
        assert_eq!(get("/x?a=1&b=100%25 ü").to_string(), "@get('/x?a=1&b=100%25 ü')");
    }

    #[test]
    fn path_encodes_a_line_break_so_the_url_stays_inside_its_string_literal() {
        let action = get("/p?q=a\nb\rc").to_string();
        assert_eq!(action, "@get('/p?q=a%0Ab%0Dc')");
        assert!(!action.contains(['\n', '\r']));
    }

    #[test]
    fn get_when_and_after_wrap_the_action_in_one_group() {
        assert_eq!(
            get("/s").form().when("ok()").after("show()").to_string(),
            "ok() && (show(), @get('/s', {contentType: 'form'}))"
        );
        assert_eq!(get("/s").when("ok()").to_string(), "ok() && (@get('/s'))");
        assert_eq!(get("/s").after("show()").to_string(), "(show(), @get('/s'))");
    }

    #[test]
    fn plain_click_takes_over_only_an_unmodified_primary_click() {
        assert_eq!(
            plain_click(get("/x")).to_string(),
            "evt.button === 0 && !evt.shiftKey && !evt.ctrlKey && !evt.altKey && !evt.metaKey \
             && (evt.preventDefault(), @get('/x'))"
        );
    }

    #[test]
    fn submit_naming_focus_enables_the_focus_field_only_for_its_own_submit() {
        let plain = submit_naming_focus().to_string();
        assert_eq!(
            plain,
            "(el.form.querySelector('input[name=focus]').value = el.id, \
             el.form.querySelector('input[name=focus]').disabled = false, \
             el.form.requestSubmit(), \
             el.form.querySelector('input[name=focus]').disabled = true)"
        );
        assert_eq!(submit_naming_focus().when("ready()").to_string(), format!("ready() && {plain}"));
    }

    const ONE_PLAIN_PRESS: &str = "!evt.repeat && !evt.defaultPrevented \
         && !evt.shiftKey && !evt.ctrlKey && !evt.altKey && !evt.metaKey";
    const LEFT: &str = "evt.key === 'ArrowLeft' && !evt.composedPath().some(n => n.scrollLeft >= 1 \
         && ['auto', 'scroll'].includes(getComputedStyle(n).overflowX))";
    const RIGHT: &str = "evt.key === 'ArrowRight' \
         && !evt.composedPath().some(n => n.scrollWidth - n.clientWidth - n.scrollLeft >= 1 \
         && ['auto', 'scroll'].includes(getComputedStyle(n).overflowX))";

    #[test]
    fn page_keys_turn_the_page_once_nothing_scrolls_further_that_way() {
        let navigate = |url: &str| Some(PageTurn::Navigate(url.to_owned()));
        assert_eq!(
            page_keys(navigate("/v?w=1&hide=a"), navigate("/v?w=3")).unwrap().to_string(),
            format!(
                "{ONE_PLAIN_PRESS} && ({LEFT} && (evt.preventDefault(), location.assign('/v?w=1&hide=a')) \
                 || {RIGHT} && (evt.preventDefault(), location.assign('/v?w=3')))"
            )
        );
    }

    #[test]
    fn page_keys_only_when_focused_refuse_a_key_from_inside_the_region() {
        let keys = page_keys(Some(PageTurn::Navigate("/v".to_owned())), None).unwrap();
        let anywhere = keys.to_string();
        assert_eq!(keys.only_when_focused().to_string(), format!("evt.target === el && {anywhere}"));
    }

    #[test]
    fn page_keys_bind_only_the_side_that_has_a_page() {
        let next = Some(PageTurn::Fetch(get("/r/_compound?page=2")));
        assert_eq!(
            page_keys(None, next).unwrap().to_string(),
            format!("{ONE_PLAIN_PRESS} && ({RIGHT} && (evt.preventDefault(), @get('/r/_compound?page=2')))")
        );
        assert!(page_keys(None, None).is_none());
    }

    #[test]
    fn page_keys_keep_a_url_inside_its_string_literal() {
        let keys = page_keys(Some(PageTurn::Navigate("/v?w=a'); alert('b".to_owned())), None).unwrap();
        assert!(
            keys.to_string().ends_with("location.assign('/v?w=a%27); alert(%27b')))"),
            "{keys}"
        );
    }

    /// Guards against a `Render` impl or pre-escaping that would double- or
    /// un-escape the splice.
    #[test]
    fn maud_escapes_the_splice() {
        let markup = maud::html! {
            a data-on:click=(get("/x?a=1&b=2")) {}
        };
        assert_eq!(markup.into_string(), r#"<a data-on:click="@get('/x?a=1&amp;b=2')"></a>"#);
    }
}
