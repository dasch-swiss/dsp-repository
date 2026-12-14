use deposit_shell::form_card;
use maud::{html, Markup};
use mosaic_tiles::link::link;

use super::login::centred;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    NotMember,
    Cancelled,
    Unavailable,
    Expired,
}

impl Refusal {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::NotMember => "Account not admitted — DaSCH Metadata Editor",
            Self::Cancelled => "Sign-in cancelled — DaSCH Metadata Editor",
            Self::Unavailable => "Sign-in unavailable — DaSCH Metadata Editor",
            Self::Expired => "Sign-in link expired — DaSCH Metadata Editor",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::NotMember => "This account cannot sign in",
            Self::Cancelled => "Sign-in cancelled",
            Self::Unavailable => "Sign-in not available",
            Self::Expired => "Sign-in link expired",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::NotMember => {
                "This Google account cannot sign in here. Use your dasch.swiss account, or sign in with a code \
                 sent by email."
            }
            Self::Cancelled => "Sign-in with Google was cancelled.",
            Self::Unavailable => {
                "Sign-in with Google is not available right now. Try again later, or sign in with a code sent by \
                 email."
            }
            Self::Expired => "This sign-in link has expired or is not valid. Start again.",
        }
    }
}

pub(crate) fn refused(refusal: Refusal) -> Markup {
    let body = html! {
        p class="text-neutral-600" { (refusal.message()) }
        p { (link("Back to sign in", "/login")) }
    };
    centred(form_card(refusal.heading(), body))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Refusal; 4] = [
        Refusal::NotMember,
        Refusal::Cancelled,
        Refusal::Unavailable,
        Refusal::Expired,
    ];

    #[test]
    fn test_refused_each_page_has_one_h1_and_one_link_back_to_sign_in() {
        for refusal in ALL {
            let out = refused(refusal).into_string();
            assert_eq!(out.matches("<h1").count(), 1, "{out}");
            assert_eq!(out.matches("<a ").count(), 1, "{out}");
            assert!(out.contains(r#"href="/login""#), "{out}");
            assert!(out.contains(">Back to sign in</a>"), "{out}");
            assert!(out.contains(refusal.message()), "{out}");
            assert!(!out.contains(r#"role="alert""#), "{out}");
        }
    }

    #[test]
    fn test_refused_titles_are_distinct() {
        let titles: std::collections::HashSet<_> = ALL.iter().map(|refusal| refusal.title()).collect();
        assert_eq!(titles.len(), ALL.len());
    }
}
