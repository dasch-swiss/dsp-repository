//! Copy-to-clipboard button tile.
//!
//! Uses a small inline `onclick` handler rather than Datastar: the clipboard API
//! and the tooltip state are client-side with no server interaction needed.

use maud::{html, Markup};

use crate::components::icon::{icon, CopyPaste};

/// The inline click handler. Copies `data-copy-text` to the clipboard, flips
/// the tooltip text to confirm, and writes the same outcome to the adjacent
/// `aria-live` status node (`this.nextElementSibling`) so screen-reader users
/// hear it announced.
///
/// Security invariant: this must stay a static literal. Caller input reaches
/// the handler only through the Maud-escaped `data-copy-text` attribute, read
/// at runtime via `this.dataset.copyText` — never interpolate caller content
/// into this string, or it becomes an XSS hole. The status strings written to
/// the live region are likewise constant literals, not caller content.
const ON_CLICK: &str = "\
var status = this.nextElementSibling;
try {
navigator.clipboard.writeText(this.dataset.copyText);
this.setAttribute('data-tip', 'Copied!');
if (status) status.textContent = 'Copied to clipboard';
var btn = this;
setTimeout(function() {
btn.setAttribute('data-tip', 'Copy');
if (status) status.textContent = '';
}, 2000);
} catch(e) {
this.setAttribute('data-tip', 'Copy failed');
if (status) status.textContent = 'Copy failed';
}";

/// [`ON_CLICK`] for [`labelled_copy_button`]: the visible word, its
/// `data-copy-label` span, shows the outcome where the other shows a tooltip.
/// It says "Copied" only once the clipboard's promise resolves, so a refused
/// write reads "Copy failed". The same security invariant holds: a static
/// literal, caller input only through `data-copy-text`.
const LABELLED_ON_CLICK: &str = "\
var status = this.nextElementSibling;
var label = this.querySelector('[data-copy-label]');
function show(word, said) {
label.textContent = word;
if (status) status.textContent = said;
}
function failed() { show('Copy failed', 'Copy failed'); }
try {
navigator.clipboard.writeText(this.dataset.copyText).then(function() {
show('Copied', 'Copied to clipboard');
setTimeout(function() { show('Copy', ''); }, 2000);
}, failed);
} catch(e) {
failed();
}";

/// The visually hidden status node both handlers write to
/// (`this.nextElementSibling`): it must directly follow the button.
fn status_node() -> Markup {
    html! {
        span class="sr-only" role="status" aria-live="polite" {}
    }
}

/// Render a ghost button that copies `text` to the clipboard on click.
///
/// Emitted with an adjacent visually-hidden `aria-live="polite"` status node so
/// success/failure is announced to assistive technology, and a `min-h-6
/// min-w-6` floor so the control meets the WCAG 2.5.8 24×24px target size.
#[must_use]
pub fn copy_button(text: &str) -> Markup {
    html! {
        button
            class="btn btn-ghost px-1 py-0.5 text-xs tooltip tooltip-left flex-shrink-0 inline-flex items-center justify-center min-h-6 min-w-6"
            aria-label="Copy"
            data-tip="Copy"
            data-copy-text=(text)
            onclick=(ON_CLICK)
        { (icon(CopyPaste, "w-4 h-4")) }
        (status_node())
    }
}

/// [`copy_button`] as a compact outline button that shows the word "Copy" beside
/// the icon, for a value the reader is asked to copy. The word is its accessible
/// name, and shows the outcome in place of a tooltip.
#[must_use]
pub fn labelled_copy_button(text: &str) -> Markup {
    html! {
        button
            type="button"
            class="btn btn-outline btn-compact flex-shrink-0"
            data-copy-text=(text)
            onclick=(LABELLED_ON_CLICK)
        {
            (icon(CopyPaste, "w-4 h-4"))
            span data-copy-label { "Copy" }
        }
        (status_node())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_button_with_copy_text_and_icon() {
        let out = copy_button("https://example.org/permalink").into_string();
        assert!(out.contains(r#"data-copy-text="https://example.org/permalink""#), "{out}");
        assert!(out.contains(r#"data-tip="Copy""#), "{out}");
        assert!(out.contains(r#"aria-label="Copy""#), "accessible name missing: {out}");
        assert!(out.contains("navigator.clipboard.writeText"), "onclick handler missing: {out}");
        assert!(out.contains(r#"class="icon w-4 h-4""#), "icon missing: {out}");
        assert!(out.contains(r#"aria-live="polite""#), "aria-live status region missing: {out}");
        assert!(out.contains(r#"role="status""#), "{out}");
    }

    #[test]
    fn labelled_shows_the_word_as_its_name_beside_the_icon() {
        let out = labelled_copy_button("0803=prod").into_string();
        assert!(out.contains(r#"data-copy-text="0803=prod""#), "{out}");
        assert!(
            out.contains("<span data-copy-label>Copy</span></button>"),
            "visible word missing: {out}"
        );
        assert!(!out.contains("aria-label"), "the visible word is the name: {out}");
        assert!(out.contains(r#"aria-live="polite""#), "aria-live status region missing: {out}");
    }

    #[test]
    fn escapes_copy_text() {
        let out = copy_button(r#"a"b<c"#).into_string();
        assert!(
            !out.contains(r#"copy-text="a"b<c""#),
            "raw quotes/anglebrackets must be escaped: {out}"
        );
        assert!(out.contains("&quot;") || out.contains("&#34;"), "{out}");
    }
}
