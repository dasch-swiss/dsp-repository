//! What a browser requests when a reader follows a rendered link or submits
//! a rendered GET form: the target a router test requests next.
//!
//! A form's submission follows the HTML form-submission rules for the
//! controls the presenter renders: every named `input` and `select` that
//! belongs to the form (as a descendant or through its `form` attribute)
//! and is not `disabled`, a checkbox or radio only when it is checked, a
//! `select`'s selected option (its first when none is), the submitter's own
//! name and value in its tree position, and no other button.

use scraper::{ElementRef, Html, Selector};

/// The `href` of the first element `selector` matches.
pub fn link_target(html: &str, selector: &str) -> String {
    let doc = Html::parse_document(html);
    let link = first(&doc, selector);
    link.value()
        .attr("href")
        .unwrap_or_else(|| panic!("`{selector}` has no href"))
        .to_owned()
}

/// The URL a browser requests when the GET form `form` matches is submitted
/// with the submit button `submitter` matches, or with no button (`None`, an
/// implicit submission).
pub fn form_target(html: &str, form: &str, submitter: Option<&str>) -> String {
    let doc = Html::parse_document(html);
    let form_el = first(&doc, form);
    assert!(
        form_el.value().attr("method").is_none_or(|m| m.eq_ignore_ascii_case("get")),
        "`{form}` is not a GET form"
    );
    let submitter_id = submitter.map(|s| first(&doc, s).id());
    let action = form_el.value().attr("action").unwrap_or("").to_owned();
    let form_id = form_el.value().attr("id");

    let controls = Selector::parse("input[name], select[name], button[name]").expect("control selector");
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for control in doc.select(&controls) {
        if !belongs_to(control, form_el, form_id) || control.value().attr("disabled").is_some() {
            continue;
        }
        let el = control.value();
        let name = el.attr("name").unwrap_or("");
        match el.name() {
            "button" => {
                if Some(control.id()) == submitter_id {
                    query.append_pair(name, el.attr("value").unwrap_or(""));
                }
            }
            "select" => {
                if let Some(value) = selected_value(control) {
                    query.append_pair(name, &value);
                }
            }
            _ => match el.attr("type").unwrap_or("text") {
                "checkbox" | "radio" => {
                    if el.attr("checked").is_some() {
                        query.append_pair(name, el.attr("value").unwrap_or("on"));
                    }
                }
                "submit" => {
                    if Some(control.id()) == submitter_id {
                        query.append_pair(name, el.attr("value").unwrap_or(""));
                    }
                }
                "button" => {}
                _ => {
                    query.append_pair(name, el.attr("value").unwrap_or(""));
                }
            },
        }
    }
    let query = query.finish();
    let action = action.split('?').next().unwrap_or("");
    if query.is_empty() {
        action.to_owned()
    } else {
        format!("{action}?{query}")
    }
}

fn first<'a>(doc: &'a Html, selector: &str) -> ElementRef<'a> {
    let parsed = Selector::parse(selector).unwrap_or_else(|e| panic!("`{selector}`: {e:?}"));
    doc.select(&parsed)
        .next()
        .unwrap_or_else(|| panic!("nothing matches `{selector}`"))
}

/// Whether `control` is submitted with `form`: its `form` attribute names
/// the form's id, or it has none and sits inside the form.
fn belongs_to(control: ElementRef, form: ElementRef, form_id: Option<&str>) -> bool {
    match control.value().attr("form") {
        Some(owner) => Some(owner) == form_id,
        None => control.ancestors().filter_map(ElementRef::wrap).any(|a| a.id() == form.id()),
    }
}

/// A `select`'s submitted value: its selected option, else its first.
fn selected_value(select: ElementRef) -> Option<String> {
    let option = Selector::parse("option").expect("option selector");
    let chosen = select
        .select(&option)
        .find(|o| o.value().attr("selected").is_some())
        .or_else(|| select.select(&option).next())?;
    Some(
        chosen
            .value()
            .attr("value")
            .map(str::to_owned)
            .unwrap_or_else(|| chosen.text().collect()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"
        <form id="f" method="get" action="/p/v?ignored=1">
          <input type="hidden" name="h" value="1">
          <input type="text" name="q" value="a b">
          <input type="checkbox" name="c" value="x" checked>
          <input type="checkbox" name="c" value="y">
          <input type="radio" name="r" value="1">
          <input type="radio" name="r" value="2" checked>
          <input type="hidden" name="off" value="z" disabled>
          <select name="s"><option value="o1">O1</option><option value="o2" selected>O2</option></select>
          <button type="submit" name="b" value="one" id="one">One</button>
          <button type="submit" name="b" value="two" id="two">Two</button>
        </form>
        <input form="f" type="hidden" name="outside" value="o">
        <input type="hidden" name="other" value="n">
        <a class="go" href="/p/x?y=1">x</a>"#;

    #[test]
    fn a_submission_holds_the_controls_a_browser_sends() {
        assert_eq!(
            form_target(PAGE, "#f", Some("#two")),
            "/p/v?h=1&q=a+b&c=x&r=2&s=o2&b=two&outside=o"
        );
    }

    #[test]
    fn an_implicit_submission_sends_no_button() {
        assert_eq!(form_target(PAGE, "#f", None), "/p/v?h=1&q=a+b&c=x&r=2&s=o2&outside=o");
    }

    #[test]
    fn a_link_target_is_its_href() {
        assert_eq!(link_target(PAGE, "a.go"), "/p/x?y=1");
    }
}
