//! The two login screens: the address form and the code-entry form.
//!
//! Both are plain `<form method="post">`, no Datastar: login has to work before
//! any script does. Neither page renders the address the user typed: the
//! browser is bound to its code by an `HttpOnly` cookie, so nothing has to be
//! carried in a hidden field, and a page with no address on it cannot leak one
//! through a screenshot, a shared URL or a cached response.
//!
//! Both take `next`, rendered into form actions and one link, never into a field
//! the reader can see or edit; the caller has checked it is a path inside this
//! service, and Maud escapes it on top. The error strings are the caller's:
//! whether a message may say "that address is not registered" is an
//! anti-enumeration decision for the handler. The `alert` tile renders
//! `role="alert"` for `Danger`, so a screen reader announces a re-rendered
//! failure on arrival.

use deposit_shell::form_card;
use maud::{html, Markup};
use mosaic_tiles::alert::{alert, AlertVariant};
use mosaic_tiles::button::{button, ButtonType};
use mosaic_tiles::text_field::{text_field, InputType};

/// `path`, carrying `next` as a query parameter when there is one. Interpolated
/// rather than encoded: the caller restricts it to unreserved characters (see
/// `safe_next` in `deposit-shell`), and Maud escapes it into the attribute.
fn with_next(path: &str, next: Option<&str>) -> String {
    match next {
        Some(next) => format!("{path}?next={next}"),
        None => path.to_string(),
    }
}

pub(crate) fn centred(card: Markup) -> Markup {
    html! {
        div class="flex justify-center py-12" { (card) }
    }
}

/// `GET /login` — ask for the address.
pub fn request_code(next: Option<&str>, error: Option<&str>, google: bool, known_addresses: &[String]) -> Markup {
    let body = html! {
        p class="text-neutral-600" {
            "Enter your email address and we will send you a six-digit code. The code is valid for ten \
             minutes and can be used once."
        }
        @if !known_addresses.is_empty() { (known_addresses_hint(known_addresses)) }
        @if let Some(message) = error {
            (alert(message).variant(AlertVariant::Danger).class("!mb-0"))
        }
        form method="post" action=(with_next("/login", next)) class="flex flex-col gap-4" {
            (email_field())
            ({
                button("Send me a code")
                    .button_type(ButtonType::Submit)
                    .class("w-full justify-center")
            })
        }
        @if google { (google_option(next)) }
    };
    centred(form_card("Sign in", body))
}

/// The login code, shown on the page instead of being sent. Rendered only where
/// `EditorConfig::reveals_login_code` holds: no mail relay, no durable database,
/// not production. Styled as a warning, naming the reason, because a page
/// showing a live credential must not look ordinary.
fn revealed_code(code: &str) -> Markup {
    let body = html! {
        p class="mt-1" {
            "This service has no mail relay and no database that outlives it, so your code is shown here instead \
             of being emailed:"
        }
        p class="font-mono text-2xl tracking-widest mt-2" { (code) }
    };
    html! {
        ({
            alert(body)
                .variant(AlertVariant::Warning)
                .title("Development deployment — no mail was sent")
                .class("!mb-0")
        })
    }
}

fn known_addresses_hint(addresses: &[String]) -> Markup {
    let body = html! {
        p class="mt-1" { "Copy one of these into the form; the code is shown on the next page:" }
        ul class="mt-2" {
            @for address in addresses {
                li {
                    code class="select-all" { (address) }
                }
            }
        }
        p class="mt-2" {
            "A depositor has to be created at "
            code { (deposit_shell::apps::editor_path!("/depositors")) }
            " first."
        }
    };
    html! {
        ({
            alert(body)
                .variant(AlertVariant::Info)
                .title("Development deployment — accounts to sign in with")
                .class("!mb-0")
        })
    }
}

/// What the code-entry page shows about the login code.
pub enum Revealed {
    /// A deployment that mails codes, or a storage failure: nothing about the code is shown.
    Hidden,
    /// The live code this browser's binding owns.
    Code(String),
    /// A revealing deployment whose binding owns no live code.
    NoCode,
}

/// Shown where a revealing deployment has no code for this browser. Hedged on
/// purpose: an empty binding also follows a cooldown in a fresh browser, a
/// lockout, the daily cap, or an expired or used code, so it must not assert
/// that no account has the address.
fn no_code_hint() -> Markup {
    let body = html! {
        p class="mt-1" {
            "No live code is bound to this browser. Usually that means no account has this address: an RDU member \
             has to create it at "
            code { (deposit_shell::apps::editor_path!("/depositors")) }
            " first, and this deployment forgets every account when it restarts. An expired or used code is not \
             shown either."
        }
    };
    html! {
        ({
            alert(body)
                .variant(AlertVariant::Info)
                .title("No code to show")
                .class("!mb-0")
        })
    }
}

/// Most people who sign in are not DaSCH members, so Google is a small text link under the code
/// form rather than a button beside it. A form, because starting the flow is a `POST`; the
/// button carries Mosaic's `link` class so it reads as a link.
fn google_option(next: Option<&str>) -> Markup {
    html! {
        form method="post" action=(with_next("/login/google", next)) class="text-center" {
            button type="submit" class="link" { "DaSCH member? Sign in with Google" }
        }
    }
}

fn email_field() -> Markup {
    html! {
        ({
            text_field("email", "Email address")
                .input_type(InputType::Email)
                .autocomplete("email")
                .autofocus()
                .required()
        })
    }
}

/// The six-digit code field. `one_time_code` is what makes a phone offer the
/// code from the message it arrived in.
fn code_field() -> Markup {
    html! {
        (text_field("code", "Six-digit code").one_time_code(6).autofocus().required())
    }
}

/// `GET /login/code`: take the six digits.
///
/// The way back is a link to `/login`, not a resend button: a resend needs the
/// address, and the only places to keep it would be a hidden field or a third
/// endpoint. `one_time_code(6)` sets `autocomplete`, `inputmode`, the pattern
/// and the length together; the tile says why they only work as a set.
pub fn enter_code(next: Option<&str>, error: Option<&str>, revealed: &Revealed) -> Markup {
    let body = html! {
        p class="text-neutral-600" {
            "If the address you gave belongs to an account, a six-digit code is on its way to it. Enter the \
             code below."
        }
        @if let Some(message) = error {
            (alert(message).variant(AlertVariant::Danger).class("!mb-0"))
        }
        @match revealed {
            Revealed::Hidden => {}
            Revealed::Code(code) => (revealed_code(code))
            Revealed::NoCode => (no_code_hint())
        }
        form method="post" action=(with_next("/login/code", next)) class="flex flex-col gap-4" {
            (code_field())
            ({
                button("Sign in")
                    .button_type(ButtonType::Submit)
                    .class("w-full justify-center")
            })
        }
        p class="text-sm text-neutral-600" {
            "Code not arrived, or expired? "
            a href=(with_next("/login", next)) class="text-primary-600 underline underline-offset-2" {
                "Start again"
            }
            "."
        }
    };
    centred(form_card("Enter your code", body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_code_posts_the_address_to_login() {
        let out = request_code(None, None, false, &[]).into_string();
        assert!(out.contains(r#"<form method="post" action="/login""#), "{out}");
        assert!(out.contains(r#"name="email""#), "{out}");
        assert!(out.contains(r#"type="email""#), "{out}");
        assert!(out.contains(r#"type="submit""#), "{out}");
    }

    #[test]
    fn test_enter_code_constrains_the_field_to_six_digits() {
        // Not validation — the server does that — but it keeps a mistyped
        // seven-digit paste from costing an attempt against the account counter.
        let out = enter_code(None, None, &Revealed::Hidden).into_string();
        assert!(out.contains(r#"<form method="post" action="/login/code""#), "{out}");
        assert!(out.contains(r#"pattern="[0-9]{6}""#), "{out}");
        assert!(out.contains(r#"maxlength="6""#), "{out}");
        assert!(out.contains(r#"inputmode="numeric""#), "{out}");
        assert!(out.contains(r#"autocomplete="one-time-code""#), "{out}");
    }

    #[test]
    fn test_both_forms_are_plain_posts_without_datastar() {
        for out in [
            request_code(None, None, false, &[]).into_string(),
            enter_code(None, None, &Revealed::Hidden).into_string(),
        ] {
            assert!(!out.contains("data-on"), "{out}");
            assert!(!out.contains("data-bind"), "{out}");
            assert!(out.contains(r#"method="post""#), "{out}");
        }
    }

    #[test]
    fn test_an_error_renders_as_an_alert_and_is_absent_otherwise() {
        let with = request_code(None, Some("Enter a valid email address."), false, &[]).into_string();
        assert!(with.contains(r#"role="alert""#), "{with}");
        assert!(with.contains("Enter a valid email address."), "{with}");
        assert!(!request_code(None, None, false, &[]).into_string().contains(r#"role="alert""#));
    }

    #[test]
    fn test_an_error_message_is_escaped() {
        let out = enter_code(None, Some("<script>alert(1)</script>"), &Revealed::Hidden).into_string();
        assert!(!out.contains("<script>alert(1)</script>"), "{out}");
        assert!(out.contains("&lt;script&gt;"), "{out}");
    }

    #[test]
    fn test_the_code_is_absent_unless_the_caller_passes_one() {
        // Every deployment that mails a code renders this page, so the block
        // appearing by accident is the failure that matters.
        let out = enter_code(None, None, &Revealed::Hidden).into_string();
        assert!(!out.contains("no mail was sent"), "{out}");
        assert!(!out.contains("alert-warning"), "{out}");
        assert!(!out.contains("No code to show"), "{out}");
    }

    #[test]
    fn test_no_code_on_a_revealing_deployment_shows_the_hint() {
        let out = enter_code(None, None, &Revealed::NoCode).into_string();
        assert!(out.contains("No code to show"), "{out}");
        assert!(out.contains("/editor/depositors"), "{out}");
        assert!(!out.contains("alert-warning"), "{out}");
    }

    #[test]
    fn test_a_revealed_code_says_why_it_is_on_the_page() {
        let out = enter_code(None, None, &Revealed::Code("482917".into())).into_string();
        assert!(out.contains("482917"), "{out}");
        assert!(out.contains("no mail relay"), "{out}");
        assert!(out.contains("alert-warning"), "{out}");
    }

    #[test]
    fn test_a_revealed_code_is_escaped() {
        // The code comes from the database, not the request; a credential rendered
        // into a page is still escaped here.
        let out = enter_code(None, None, &Revealed::Code("<script>alert(1)</script>".into())).into_string();
        assert!(!out.contains("<script>alert(1)</script>"), "{out}");
        assert!(out.contains("&lt;script&gt;"), "{out}");
    }

    #[test]
    fn test_neither_page_carries_an_address_field_to_repost() {
        let out = enter_code(None, None, &Revealed::Hidden).into_string();
        assert!(!out.contains(r#"type="hidden""#), "{out}");
        assert!(!out.contains(r#"name="email""#), "{out}");
    }

    #[test]
    fn test_the_way_back_from_the_code_page_is_a_get_link() {
        let out = enter_code(None, None, &Revealed::Hidden).into_string();
        assert!(out.contains(r#"<a href="/login""#), "{out}");
    }

    #[test]
    fn test_a_destination_survives_both_screens_and_the_way_back() {
        // Without it, someone who follows a link into a project and is sent to
        // sign in lands on the root afterwards and has to find their way again.
        let first = request_code(Some("/editor/projects/0801"), None, false, &[]).into_string();
        assert!(first.contains(r#"action="/login?next=/editor/projects/0801""#), "{first}");

        let second = enter_code(Some("/editor/projects/0801"), None, &Revealed::Hidden).into_string();
        assert!(
            second.contains(r#"action="/login/code?next=/editor/projects/0801""#),
            "{second}"
        );
        assert!(second.contains(r#"<a href="/login?next=/editor/projects/0801""#), "{second}");
    }

    #[test]
    fn test_the_destination_never_becomes_a_field_the_reader_can_edit() {
        // In the action, not the form body: an editable field invites a reader to
        // change where signing in sends them.
        let out = request_code(Some("/editor/projects/0801"), None, false, &[]).into_string();
        assert!(!out.contains(r#"name="next""#), "{out}");
        assert!(!out.contains(r#"type="hidden""#), "{out}");
    }

    #[test]
    fn test_a_destination_cannot_break_out_of_the_attribute_it_is_rendered_into() {
        // The server validates it first; this is the second layer.
        let out = request_code(Some(r#"/x" onmouseover="alert(1)"#), None, false, &[]).into_string();
        assert!(!out.contains(r#"onmouseover="alert(1)""#), "{out}");
        assert!(out.contains("&quot;"), "{out}");
    }

    #[test]
    fn test_request_code_without_google_equals_the_page_before_google_sign_in() {
        let plain = include_str!("../../testdata/login-without-google.html");
        assert_eq!(request_code(None, None, false, &[]).into_string(), plain.trim_end());
        let with_next_and_error = include_str!("../../testdata/login-without-google-next-and-error.html");
        assert_eq!(
            request_code(Some("/editor/projects/0801"), Some("Enter a valid email address."), false, &[]).into_string(),
            with_next_and_error.trim_end()
        );
    }

    #[test]
    fn test_request_code_with_google_is_the_plain_page_plus_one_link_under_the_form() {
        for (next, error) in [
            (None, None),
            (Some("/editor/projects/0801"), Some("Enter a valid email address.")),
        ] {
            let out = request_code(next, error, true, &[]).into_string();
            let link = google_option(next).into_string();
            assert_eq!(out.matches(&link).count(), 1, "{out}");
            assert_eq!(out.replace(&link, ""), request_code(next, error, false, &[]).into_string());
            let address = out
                .find(r#"<form method="post" action="/login"#)
                .unwrap_or_else(|| panic!("{out}"));
            assert!(address < out.find(&link).unwrap(), "{out}");
        }
    }

    #[test]
    fn test_known_addresses_are_listed_above_the_form_for_copying() {
        let addresses = ["rdu@example.test".to_string(), "second@example.test".to_string()];
        let out = request_code(None, None, false, &addresses).into_string();
        for address in &addresses {
            assert!(out.contains(&format!(r#"<code class="select-all">{address}</code>"#)), "{out}");
        }
        assert!(out.contains("Development deployment"), "{out}");
        let hint = out.find("rdu@example.test").unwrap();
        let form = out.find(r#"<form method="post" action="/login""#).unwrap();
        assert!(hint < form, "{out}");
    }

    #[test]
    fn test_a_known_address_is_escaped() {
        let out = request_code(None, None, false, &["<script>alert(1)</script>".to_string()]).into_string();
        assert!(!out.contains("<script>alert(1)</script>"), "{out}");
        assert!(out.contains("&lt;script&gt;"), "{out}");
    }

    #[test]
    fn test_the_google_link_posts_to_login_google_carrying_next() {
        let out = request_code(Some("/editor/projects/0801"), None, true, &[]).into_string();
        assert!(
            out.contains(
                r#"<form method="post" action="/login/google?next=/editor/projects/0801" class="text-center"><button type="submit" class="link">DaSCH member? Sign in with Google</button></form>"#
            ),
            "{out}"
        );
    }
}
