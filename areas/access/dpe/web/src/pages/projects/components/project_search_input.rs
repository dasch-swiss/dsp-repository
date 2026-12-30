use maud::{html, Markup};
use mosaic_tiles::icon::{icon, IconSearch};
use shared_datastar as datastar;

use super::project_filters_content::FILTER_FORM_ID;
use crate::domain::ProjectQuery;

/// Keyboard navigation for the search-results dropdown.
/// Uses native JS (not Datastar) because it manipulates DOM classes on
/// server-rendered result items.
const SEARCH_KEYBOARD_NAV: &str = "\
var results = document.getElementById('search-results');\
if (!results) return;\
var items = results.querySelectorAll('a');\
if (items.length === 0) return;\
var active = results.querySelector('.bg-neutral-100');\
var idx = active ? Array.from(items).indexOf(active) : -1;\
if (event.key === 'ArrowDown') {\
  event.preventDefault();\
  idx = Math.min(idx + 1, items.length - 1);\
} else if (event.key === 'ArrowUp') {\
  event.preventDefault();\
  idx = Math.max(idx - 1, 0);\
} else if (event.key === 'Enter' && idx >= 0) {\
  event.preventDefault();\
  window.location.href = items[idx].getAttribute('href');\
  return;\
} else if (event.key === 'Escape') {\
  results.style.display = 'none';\
  return;\
} else {\
  return;\
}\
items.forEach(function(el) {\
  el.classList.remove('bg-neutral-100');\
  el.classList.add('hover:bg-neutral-100');\
});\
if (idx >= 0 && items[idx]) {\
  items[idx].classList.add('bg-neutral-100');\
  items[idx].classList.remove('hover:bg-neutral-100');\
}";

/// The search box with its suggestions. It is a field of the facet form (`form`), so a search
/// and its suggestions keep the checked filters, and a changed filter keeps the term.
pub fn project_search_input(query: &ProjectQuery) -> Markup {
    let suggestions = datastar::get("/dpe/projects/search").form_with_id(FILTER_FORM_ID);
    html! {
        div class="relative flex-1" data-signals="{_suggesting: false}" {
            label
                class="flex w-full items-center gap-2 rounded-md border border-neutral-300 bg-white h-10 px-3 focus-within:border-primary-600 focus-within:ring-1 focus-within:ring-primary-600"
            {
                (icon(IconSearch, "w-4 h-4 opacity-50 shrink-0"))
                input
                    type="search"
                    name="search"
                    form=(FILTER_FORM_ID)
                    value=(query.search())
                    placeholder="Search projects..."
                    aria-label="Search projects"
                    class="grow min-w-0 bg-transparent outline-none text-sm/[1.5] text-neutral-950"
                    role="combobox"
                    aria-autocomplete="list"
                    aria-controls="search-results"
                    aria-expanded="false"
                    data-attr:aria-expanded="$_suggesting && $_search.length > 0 ? 'true' : 'false'"
                    data-bind:_search
                    "data-on:input__debounce.300ms"=(suggestions)
                    data-on:input="$_suggesting = true"
                    "data-on:blur__debounce.200ms"="$_suggesting = false"
                    onkeydown=(SEARCH_KEYBOARD_NAV);
            }
            div id="search-results"
                role="listbox"
                aria-label="Search results"
                data-show="$_suggesting && $_search.length > 0"
                class="absolute top-full left-0 right-0 mt-1 bg-white border border-neutral-200 rounded-lg shadow-lg z-[100] p-2" {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_a_field_of_the_facet_form() {
        let out = project_search_input(&ProjectQuery::default()).into_string();
        assert!(out.contains(r#"name="search" form="project-filters""#), "{out}");
        assert!(!out.contains("<form"), "{out}");
        assert!(out.contains(r#"role="combobox""#), "{out}");
    }

    #[test]
    fn holds_the_term_the_list_was_searched_with() {
        let out = project_search_input(&ProjectQuery::from_query_str("search=%22a%22+b")).into_string();
        assert!(
            out.contains(r#"name="search" form="project-filters" value="&quot;a&quot; b""#),
            "{out}"
        );
    }

    #[test]
    fn preserves_datastar_bindings_verbatim() {
        let out = project_search_input(&ProjectQuery::default()).into_string();
        assert!(out.contains("data-bind:_search"), "{out}");
        // Dotted attribute name survives as a literal name (not an escaped value).
        assert!(
            out.contains(r#"data-on:input__debounce.300ms="@get('/dpe/projects/search', {contentType: 'form', selector: '#project-filters'})""#),
            "{out}"
        );
        assert!(out.contains(r#"data-on:input="$_suggesting = true""#), "{out}");
        assert!(!out.contains("data-on:focus"), "{out}");
        assert!(out.contains("data-on:blur__debounce.200ms"), "{out}");
        assert!(out.contains(r#"data-signals="{_suggesting: false}""#), "{out}");
    }

    #[test]
    fn renders_results_listbox() {
        let out = project_search_input(&ProjectQuery::default()).into_string();
        assert!(out.contains(r#"id="search-results""#), "{out}");
        assert!(out.contains(r#"role="listbox""#), "{out}");
        // Maud HTML-escapes literal attribute values (`&`→`&amp;`, `>`→`&gt;`);
        // the browser decodes them back when Datastar reads the expression.
        assert!(
            out.contains(r#"data-show="$_suggesting &amp;&amp; $_search.length &gt; 0""#),
            "{out}"
        );
    }
}
