//! The 403 page.
//!
//! A bare 403 is a dead end in a browser: the reader is signed in and has no
//! control to press, so the status is carried by a page inside the shell with
//! one way back. The message is the caller's: whether a reader may be
//! told what a page holds differs by case.

use maud::Markup;

use crate::view::Home;

/// The body of a 403, above a link to `home`.
pub fn forbidden(message: &str, home: Home) -> Markup {
    super::status_page("403", "You do not have access to this page", message, home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_page_carries_the_callers_message() {
        let out = forbidden("This project is not assigned to you.", Home::PROJECTS).into_string();
        assert!(out.contains("This project is not assigned to you."), "{out}");
    }

    #[test]
    fn test_the_page_offers_a_route_back() {
        let out = forbidden("nope", Home::PROJECTS).into_string();
        assert!(out.contains(r#"<a href="/editor/projects""#), "{out}");
    }

    #[test]
    fn test_forbidden_staff_home_links_to_the_start_page_without_projects() {
        let out = forbidden("nope", Home::START).into_string();
        crate::pages::assert_status_page(&out, "403", Home::START);
        assert!(!out.contains("projects"), "{out}");
    }

    #[test]
    fn test_the_message_is_escaped() {
        let out = forbidden("<script>alert(1)</script>", Home::PROJECTS).into_string();
        assert!(!out.contains("<script>alert(1)</script>"), "{out}");
        assert!(out.contains("&lt;script&gt;"), "{out}");
    }

    #[test]
    fn test_the_status_code_precedes_the_heading_and_the_page_links_to_projects() {
        let out = forbidden("nope", Home::PROJECTS).into_string();
        crate::pages::assert_status_page(&out, "403", Home::PROJECTS);
    }
}
