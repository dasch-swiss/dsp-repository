//! The search help: a popover of the search page, and the one of a reading
//! page's view-scoped search.

use maud::{html, Markup};

use crate::ir::search_query::{
    BUDGET, MAX_QUERY_CHARS, MAX_QUERY_WORDS, MAX_TERMS, MIN_INFIX_CHARS, MIN_WILDCARD_CHARS,
};
use crate::prefix::{POPOVER_BODY_CLASS, POPOVER_CLASS, POPOVER_CLOSE_CLASS, POPOVER_HEAD_CLASS, POPOVER_LABEL_CLASS};
use crate::presenter::search_service::{HelpFacts, NotesIndexed};

/// The id of the help popover, which the form's help button opens.
pub const HELP_POPOVER_ID: &str = "search-help";

/// The id of the popover the view-scoped search's "?" button opens.
pub const SCOPED_HELP_ID: &str = "scoped-search-help";

/// A search as the reader types it, set apart from the explanation.
fn example(text: &str) -> Markup {
    html! {
        code.example { (text) }
    }
}

/// A passage a search finds, in quotes, its hits marked: `parts` alternate
/// text and hit, starting with text.
fn found(parts: &[&str]) -> Markup {
    html! {
        q.found {
            @for (i, part) in parts.iter().enumerate() {
                @if i % 2 == 1 {
                    mark { (part) }
                } @else { (part) }
            }
        }
    }
}

/// The project's spelling substitutions, when it has any.
fn substitution_list(substitutions: &[(&str, &str)]) -> Markup {
    html! {
        @if !substitutions.is_empty() {
            "In this edition these spellings also count as the same:"
            ul.substitutions {
                @for (from, to) in substitutions {
                    li { (from) " → " (to) }
                }
            }
        }
    }
}

/// The frame of a help popover: `id`, its title, its body.
pub fn help_frame(id: &str, title: &str, body: Markup) -> Markup {
    let label = format!("{id}-label");
    html! {
        div #(id) class={ (POPOVER_CLASS) " search-help" } popover role="dialog" aria-labelledby=(label) {
            div class=(POPOVER_HEAD_CLASS) {
                span #(label) class=(POPOVER_LABEL_CLASS) { (title) }
                button
                    class=(POPOVER_CLOSE_CLASS)
                    type="button"
                    popovertarget=(id)
                    popovertargetaction="hide"
                    aria-label="Close"
                {
                    span aria-hidden="true" { "×" }
                }
            }
            div class=(POPOVER_BODY_CLASS) { (body) }
        }
    }
}

/// What one result is, after the example of several words.
enum ResultScope<'a> {
    /// The project search: each part of the corpus has its own.
    Edition,
    /// A view-scoped search: the view's `search.scoped_result_name`, and
    /// whether the view lists configured result sets.
    View { name: Option<&'a str>, result_sets: bool },
}

/// The wildcard examples as dt/dd pairs, for a `dl`.
pub fn wildcard_entries() -> Markup {
    html! {
        dt { (example("tribun*")) }
        dd {
            ({
                format!(
                    "All words beginning with these characters; at least {MIN_WILDCARD_CHARS} before the *. Finds ",
                )
            })
            (found(&["", "tribunus", ""]))
            ", "
            (found(&["", "tribunicia", ""]))
            ", …"
        }
        dt { (example("*geld")) }
        dd {
            ({
                format!(
                    "All words ending with these characters; at least {MIN_WILDCARD_CHARS} after the *. Finds ",
                )
            })
            (found(&["", "Kostgeld", ""]))
            "."
        }
        dt { (example("*ottes*")) }
        dd {
            ({
                format!(
                    "All words containing these characters; at least {MIN_INFIX_CHARS} between the two *. Finds ",
                )
            })
            (found(&["", "gottesfürchtig", ""]))
            "."
        }
    }
}

/// Where a * does not work, when the profile does not index it as a
/// character to escape.
pub fn wildcard_position_note(facts: &HelpFacts<'_>) -> Markup {
    html! {
        @if !facts.escapable.contains(&'*') {
            p {
                "A * only works at the start or end of a word: "
                (example("Stra*burg"))
                " searches “Stra” followed by “burg”, and in "
                (example("Cicero * Attico"))
                " the * is ignored."
            }
        }
    }
}

/// "Writing a search": examples of what a search can be, each with what
/// it finds, then where a * does not work and how versions are searched.
fn writing_section(scope: ResultScope<'_>, facts: &HelpFacts<'_>) -> Markup {
    let escapes = facts.escapable.iter().map(|c| format!("\\{c}")).collect::<Vec<_>>().join(" ");
    html! {
        section {
            h2 { "Writing a search" }
            dl {
                dt { (example("Cleopatra Caesar")) }
                dd {
                    @match scope {
                        ResultScope::Edition => {
                            "Every word must occur in the same scope defined by the edition, e.g. a \
                             page, a letter or a paragraph, depending on what the edition defines as \
                             one result for each part of its corpus. Where a part lists entries such \
                             as persons, a passage outside every entry counts as one result, listed \
                             under “Other passages”."
                        }
                        ResultScope::View { name, result_sets } => {
                            @match name {
                                Some(name) => {
                                    "Every word must occur in the same result. In this view, one \
                                     result is "
                                    strong { (name) }
                                    "."
                                }
                                None => {
                                    "Every word must occur in the same result: what the edition \
                                     defines as one result for this part of its corpus, e.g. a page, \
                                     a letter or a paragraph."
                                }
                            }
                            @if result_sets {
                                " A passage outside every listed entry counts as one result, listed \
                                 under “Other passages”."
                            }
                        }
                    }
                }
                dt { (example("\"Cicero Attico\"")) }
                dd {
                    "A phrase: the words exactly, adjacent and in this order. Finds "
                    (found(&["… ", "Cicero Attico", " …"]))
                    ", not "
                    (found(&["… Cicero et Attico …"]))
                    "."
                }
                dt { (example("\"Cicero Att*\"")) }
                dd {
                    "In a phrase, a * works at the start of its first word and at the end of its \
                     last word. Finds "
                    (found(&["… ", "Cicero Attico", " …"]))
                    "."
                }
                (wildcard_entries())
                dt { (example("tribun* potest*")) }
                dd {
                    "Wildcard words combine with each other and with plain words. Finds "
                    (found(&["… ", "tribunicia", " ", "potestas", " …"]))
                    "; "
                    (example("hoch* *ottes* *geld"))
                    " finds, for example, "
                    ({
                        found(
                            &[
                                "… von der ",
                                "hochgeborenen",
                                " und ",
                                "gottesfürchtigen",
                                " Frau von M. das schuldende ",
                                "Kostgeld",
                                " …",
                            ],
                        )
                    })
                    "."
                }
                @if !escapes.is_empty() {
                    dt { (example(&escapes)) }
                    dd { "Search for the character itself (escaping)." }
                }
            }
            (wildcard_position_note(facts))
            p {
                "Where an edition records corrections or alternatives (such as deleted and added \
                 text), each version is searched: a word is found in any version, and a phrase \
                 within one version."
            }
        }
    }
}

/// What normalization does: the folding, the project's substitutions and
/// the normalised forms an edition records. `always_insensitive` drops the
/// condition on case-insensitive search.
fn normalization(facts: &HelpFacts<'_>, always_insensitive: bool) -> Markup {
    html! {
        p {
            "Normalization widens the search: accents and other marks are ignored"
            @if always_insensitive { ", ſ counts as s and ß as ss." } @else {
                "; in case-insensitive search, ſ also counts as s and ß as ss."
            }
            @if !facts.substitutions.is_empty() {
                br;
                (substitution_list(&facts.substitutions))
            }
        }
        p {
            "Where the edition records a normalised form in its encoding, such as \
             @norm=\"salutem dicit\" for “S.D.”, the normalised form is found: "
            (example("Cicero Attico salutem dicit"))
            " finds "
            (found(&["", "Cicero", " ", "Attico", " ", "S.D.", ""]))
            ". This covers, for example, words hyphenated across a line or modernised \
             spellings, as far as the edition records them."
        }
    }
}

/// The filters: how their values combine.
fn filters_section() -> Markup {
    html! {
        section {
            h2 { "Filters" }
            p {
                "Values of one filter widen the search; several filters narrow it. A value that \
                 cannot be combined with the current selection is not available. Only text within \
                 the selected values counts."
            }
        }
    }
}

/// "Not searchable": what no search finds, and how this edition indexes
/// notes.
fn not_searchable_section(facts: &HelpFacts<'_>) -> Markup {
    html! {
        section {
            h2 { "Not searchable" }
            ul {
                li {
                    "Attribute values other than normalised forms, including printed ones such as verse numbers"
                }
                li { "Text added by styles (CSS), such as brackets or icons, e.g. “[sic]”" }
                li {
                    "The header of a file and back matter; by default also inline notes, running heads and catchwords"
                }
            }
            p {
                "Whether notes are searched depends on how an edition is indexed. "
                @let notes = &facts.notes;
                @match notes {
                    NotesIndexed::All => "In this edition, notes are searched."
                    NotesIndexed::None => "In this edition, notes are not searched."
                    NotesIndexed::Some => "In this edition, some notes are searched."
                }
            }
        }
    }
}

/// "Limits": how large a search may be.
fn limits_section() -> Markup {
    html! {
        section {
            h2 { "Limits" }
            ul {
                li {
                    ({
                        format!(
                            "At most {MAX_QUERY_WORDS} words, words in quotes included, and {MAX_QUERY_CHARS} characters.",
                        )
                    })
                }
                li {
                    ({
                        format!(
                            "A * that matches more than {terms} words searches the {terms} most frequent; the result says it is incomplete.",
                            terms = super::thousands(MAX_TERMS),
                        )
                    })
                }
                li {
                    ({
                        format!(
                            "A search that takes longer than {} seconds stops; narrow it and search again.",
                            BUDGET.as_secs(),
                        )
                    })
                }
            }
        }
    }
}

/// The id of the help popover of the finder's free-text chips.
pub const FINDER_TEXT_HELP_ID: &str = "finder-panel-text-help";

/// The help of the finder's free-text chips, `label` being the field's
/// label; `search` is the project search's URL.
pub fn chip_help_popover(label: &str, facts: &HelpFacts<'_>, search: &str) -> Markup {
    let phrase = html! {
        dl {
            dt { (example("Cicero Attico")) }
            dd {
                "A chip of several words is one phrase: the words exactly, adjacent and in this \
                 order. Finds "
                (found(&["… ", "Cicero Attico", " …"]))
                ", not "
                (found(&["… Cicero et Attico …"]))
                ". For words anywhere in a unit, add each as \
                 its own chip; the unit then needs only one of them."
            }
        }
    };
    let limits = html! {
        ul {
            li { (format!("At most {MAX_QUERY_WORDS} words across all chips.")) }
            li {
                ({
                    format!(
                        "A chip whose * matches more than {terms} words is marked “too broad” and finds nothing.",
                        terms = super::thousands(MAX_TERMS),
                    )
                })
            }
            li {
                ({
                    format!(
                        "Chips not searched within {} seconds are marked “not answered in time” and find nothing.",
                        BUDGET.as_secs(),
                    )
                })
            }
        }
    };
    let body = html! {
        section {
            h2 { "Chips" }
            p {
                "Type a word or phrase and press Enter, or select “+”, to add it as a chip; “×” removes it."
            }
            p {
                "Chips widen the list: a unit is found when it holds any of them. Together, the \
                     chips narrow the list with the other filters and ranges: two chips work like \
                     two selected values of one filter."
            }
            (phrase)
        }
        section {
            h2 { "Wildcards" }
            dl {
                dt { (example("Cicero Att*")) }
                dd {
                    "In a chip of several words, a * works at the start of its first word and \
                         at the end of its last word. Finds "
                    (found(&["… ", "Cicero Attico", " …"]))
                    "."
                }
                (wildcard_entries())
            }
            (wildcard_position_note(facts))
        }
        section {
            h2 { "Normalization" }
            (normalization(facts, true))
            p {
                "Upper and lower case count as the same. There is no typo tolerance, and the \
                     search is not diplomatic: apart from normalization, a word must match letter \
                     for letter."
            }
            p {
                "For diplomatic, case-sensitive or typo-tolerant (“fuzzy”) search, use the "
                a href=(search) { "search of the whole edition" }
                "."
            }
        }
        section {
            h2 { "Limits" }
            (limits)
        }
        (not_searchable_section(facts))
    };
    help_frame(FINDER_TEXT_HELP_ID, &format!("Help on {label}"), body)
}

/// What the help of a view-scoped search says about it.
pub struct ScopedHelp<'a> {
    /// The name of the view it searches.
    pub view: &'a str,
    /// What one of its results is (`search.scoped_result_name`).
    pub result_name: Option<&'a str>,
    /// The view lists configured result sets.
    pub result_sets: bool,
    /// It offers filters.
    pub filters: bool,
    pub facts: &'a HelpFacts<'a>,
    /// The project search's URL.
    pub search: &'a str,
}

/// The help of a view-scoped search: what it searches and how it finds.
pub fn scoped_help_popover(help: &ScopedHelp<'_>) -> Markup {
    let help_body = html! {
        p.intro {
            "Searches only within "
            strong { "‘" (help.view) "’" }
            "."
        }
        ({
            writing_section(
                ResultScope::View {
                    name: help.result_name,
                    result_sets: help.result_sets,
                },
                help.facts,
            )
        })
        section {
            h2 { "Normalization" }
            (normalization(help.facts, true))
        }
        section {
            h2 { "Case and typo tolerance" }
            p {
                "Upper and lower case count as the same. There is no typo tolerance: apart \
                 from normalization, a word must match letter for letter."
            }
            p {
                "For more search options use the "
                a href=(help.search) { "search of the whole edition" }
                ": it offers diplomatic search, case-sensitive search and typo tolerance \
                 (“fuzzy” search)."
            }
        }
        @if help.filters { (filters_section()) }
        (not_searchable_section(help.facts))
        (limits_section())
    };
    help_frame(SCOPED_HELP_ID, "Search this view", help_body)
}

/// The search help: how to write a search, its options and filters, what
/// is not searched and its limits. A popover of the search page, so
/// reading it keeps the search in view.
pub fn help_popover(facts: &HelpFacts<'_>) -> Markup {
    let help_body = html! {
        (writing_section(ResultScope::Edition, facts))
        section {
            h2 { "Options" }
            dl {
                dt { "Normalized" }
                dd { (normalization(facts, false)) }
                dt { "Diplomatic" }
                dd {
                    "Characters as in the source: ſ and s, ligatures and diacritics stay distinct."
                }
                dt { "Case" }
                dd {
                    "Insensitive: upper and lower case count as the same. Sensitive: they count \
                     as different; "
                    (example("Keller"))
                    " finds "
                    (found(&["", "Keller", ""]))
                    " but not “KELLER”. Case-sensitive search has no typo tolerance."
                }
                dt { "Typo tolerance (fuzzy)" }
                dd {
                    "Off by default; offered only in normalized, case-insensitive search. \
                     Words of 4 or more characters also match with one difference, above 7 \
                     characters with two: "
                    (example("Gottfreid"))
                    " also finds "
                    (found(&["", "Gottfried", ""]))
                    ". Not for phrases (words in quotes, or a word that splits into \
                     several, such as S.D.) and not for words with a *."
                }
            }
        }
        (filters_section())
        (not_searchable_section(facts))
        (limits_section())
    };
    help_frame(HELP_POPOVER_ID, "Search help", help_body)
}
