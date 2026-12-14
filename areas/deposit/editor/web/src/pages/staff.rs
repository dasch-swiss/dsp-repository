use maud::{html, Markup};
use mosaic_tiles::button::{button, ButtonType, ButtonVariant};

pub const TITLE: &str = "Signed in as a DaSCH member — DaSCH Metadata Editor";

pub fn staff() -> Markup {
    let sign_out = button("Sign out")
        .button_type(ButtonType::Submit)
        .variant(ButtonVariant::Primary);
    html! {
        div class="max-w-2xl py-12" {
            h1 class="font-display font-semibold text-2xl text-neutral-900 mb-2" {
                "You are signed in as a DaSCH member"
            }
            p class="text-neutral-600 mb-2" { "The editor has nothing for you yet." }
            p class="text-neutral-600 mb-6" { "Ask RDU if you need access to a project." }
            form method="post" action="/logout" { (sign_out) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_staff_page_has_one_h1_and_signs_out_by_post() {
        let out = staff().into_string();
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains("Ask RDU if you need access to a project."), "{out}");
        assert!(out.contains(r#"<form method="post" action="/logout">"#), "{out}");
        assert!(out.contains(r#"type="submit""#), "{out}");
        assert!(!out.contains("<a "), "no link: Staff reaches no other page: {out}");
    }
}
