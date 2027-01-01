//! The Overrides page, `GET /vre-bridge/overrides`: the effective allowlist, a Remove button per
//! project and one form to add or move a project; the confirmation each change passes through;
//! and the drift banner, shown on every page but the confirmation while the effective allowlist
//! differs from the environment's.

use deposit_shell::apps::bridge_path;
use maud::{html, Markup};
use mosaic_tiles::alert::{alert, AlertVariant};
use mosaic_tiles::button::{button, ButtonSize, ButtonType, ButtonVariant};
use mosaic_tiles::copy_button::labelled_copy_button;
use mosaic_tiles::link::link;
use mosaic_tiles::select::select;
use mosaic_tiles::table::{table, table_cell, table_head_cell};
use mosaic_tiles::text_field::text_field;
use mosaic_tiles::textarea::textarea;

use crate::{render, Frame, H1, H2, MUTED};

/// The Overrides page, where every change is applied.
pub const OVERRIDES_HREF: &str = bridge_path!("/overrides");

/// Where the page's forms send a change to be confirmed.
pub const CONFIRM_HREF: &str = bridge_path!("/overrides/confirm");

/// How the effective allowlist differs from the environment's, for the banner.
#[derive(Debug, Clone)]
pub struct Drift<'a> {
    /// By shortcode.
    pub differences: Vec<Difference<'a>>,
    /// The effective allowlist as an `EDITOR_VRE_BRIDGE_ALLOWLIST` value.
    pub target: &'a str,
}

/// One project the effective allowlist lists otherwise than the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difference<'a> {
    Added { shortcode: &'a str, server: &'a str },
    Removed { shortcode: &'a str },
    Moved { shortcode: &'a str, from: &'a str, to: &'a str },
}

impl Difference<'_> {
    /// "added 0854 from rdu-31", "removed 0868", "083C: rdu-31 › stage".
    fn words(self) -> String {
        match self {
            Self::Added { shortcode, server } => format!("added {shortcode} from {server}"),
            Self::Removed { shortcode } => format!("removed {shortcode}"),
            Self::Moved { shortcode, from, to } => format!("{shortcode}: {from} › {to}"),
        }
    }
}

/// The drift banner: what differs, the value that would make it lasting with a Copy button, and
/// where to set it. A Warning: the member must act in ops-deploy, or a restart reverts it.
pub(crate) fn banner(drift: Drift<'_>) -> Markup {
    let differences: Vec<String> = drift.differences.iter().map(|d| d.words()).collect();
    let target = textarea("allowlist-target", "Target value of EDITOR_VRE_BRIDGE_ALLOWLIST")
        .rows(1)
        .value(drift.target)
        .readonly()
        .label_hidden();
    let content = html! {
        div class="flex flex-col gap-3" {
            p {
                "This process runs a different allowlist than its environment ("
                (differences.join("; "))
                "); a restart reverts it and, where needed, refreshes what was moved or removed."
            }
            div class="flex items-start gap-2 max-w-2xl" {
                div class="flex-1 min-w-0" { (target) }
                (labelled_copy_button(drift.target))
            }
            p class="text-sm" {
                "Set as "
                code { "EDITOR_VRE_BRIDGE_ALLOWLIST" }
                " in ops-deploy's "
                code { "deposit" }
                " stack: "
                code { "host_vars/deposit-stage-01.yml" }
                " or "
                code { "host_vars/deposit-prod-01.yml" }
                "."
            }
        }
    };
    html! {
        (alert(content).variant(AlertVariant::Warning).class("!mb-0"))
    }
}

/// What the Overrides page shows.
#[derive(Debug, Clone)]
pub struct Page<'a> {
    pub drift: Option<Drift<'a>>,
    /// The effective allowlist, sorted by shortcode.
    pub rows: &'a [Row<'a>],
    /// The fully configured servers' ids, the form's choices.
    pub servers: &'a [&'a str],
    /// "Nothing changed.", from the redirect after a change that changed nothing.
    pub unchanged: bool,
    /// Why the change sent was refused, in one line.
    pub refusal: Option<&'a str>,
    pub form: AddForm<'a>,
}

/// One project of the effective allowlist.
#[derive(Debug, Clone, Copy)]
pub struct Row<'a> {
    pub shortcode: &'a str,
    pub server: &'a str,
    pub change: Option<RowChange<'a>>,
}

/// How a listed project differs from the environment's allowlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChange<'a> {
    /// The environment does not list it.
    Added,
    /// The environment lists it with this server.
    Was(&'a str),
}

/// The add-or-move form's values, kept on a refusal, and the field at fault.
#[derive(Debug, Clone, Copy, Default)]
pub struct AddForm<'a> {
    pub shortcode: &'a str,
    pub server: &'a str,
    /// The field the refusal is about; it carries the refusal and is focused.
    pub at_fault: Option<Field>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Project,
    Server,
}

/// The Overrides page; a refusal's re-render is titled "Error: Overrides", since a whole-list
/// refusal has no field to focus and the title is read first.
#[must_use]
pub fn page(frame: &Frame<'_>, page: Page<'_>) -> Markup {
    let table = allowlist_table(page.rows);
    let form = add_form(page.servers, page.form, page.refusal);
    let content = html! {
        div class="flex flex-col gap-12 py-12" {
            h1 class=(H1) { "Overrides" }
            @if let Some(drift) = page.drift { (banner(drift)) }
            @if page.unchanged {
                (alert("Nothing changed.").variant(AlertVariant::Info).class("!mb-0"))
            }
            @if let Some(refusal) = page.refusal {
                (alert(refusal).variant(AlertVariant::Danger).class("!mb-0"))
            }
            section class="flex flex-col gap-3" aria-labelledby="allowlist-h" {
                h2 id="allowlist-h" class=(H2) { "Allowlist" }
                (table)
            }
            (form)
        }
    };
    let title = if page.refusal.is_some() {
        "Error: Overrides"
    } else {
        "Overrides"
    };
    render(frame, title, frame.nav(), content)
}

fn allowlist_table(rows: &[Row<'_>]) -> Markup {
    let change = html! {
        span class="sr-only" { "Override" }
    };
    let actions = html! {
        span class="sr-only" { "Actions" }
    };
    let head = html! {
        tr {
            (table_head_cell("Project"))
            (table_head_cell("Server"))
            (table_head_cell(change))
            (table_head_cell(actions))
        }
    };
    let body = html! {
        @for row in rows {
            tr {
                th class="data-table-cell font-normal text-left" scope="row" {
                    span class="font-mono" { (row.shortcode) }
                }
                (table_cell(row.server))
                (table_cell(change_cell(row.change)))
                (table_cell(remove_form(row.shortcode)))
            }
        }
    };
    html! {
        (table("Allowlist").head(head).body(body).align_middle())
    }
}

fn change_cell(change: Option<RowChange<'_>>) -> Markup {
    match change {
        Some(RowChange::Added) => html! {
            span class=(MUTED) { "added" }
        },
        Some(RowChange::Was(server)) => html! {
            span class=(MUTED) { "was " (server) }
        },
        None => html! {},
    }
}

/// A project's Remove button: a `GET` to the confirmation, named with the shortcode.
fn remove_form(shortcode: &str) -> Markup {
    let submit = button("Remove")
        .button_type(ButtonType::Submit)
        .variant(ButtonVariant::Danger)
        .size(ButtonSize::Compact)
        .aria_label(format!("Remove {shortcode}"));
    html! {
        form method="get" action=(CONFIRM_HREF) {
            input type="hidden" name="action" value="remove";
            input type="hidden" name="shortcode" value=(shortcode);
            (submit)
        }
    }
}

/// The one form that adds a project or moves a listed one, sent to the confirmation by `GET`.
fn add_form(servers: &[&str], form: AddForm<'_>, refusal: Option<&str>) -> Markup {
    let mut project = text_field("shortcode", "Project")
        .placeholder("0000")
        .value(form.shortcode)
        .required();
    let mut server = select("server", "Server")
        .required()
        .options(servers.iter().map(|id| (*id, *id)))
        .selected(form.server);
    match (form.at_fault, refusal) {
        (Some(Field::Project), Some(refusal)) => project = project.error(refusal).autofocus(),
        (Some(Field::Server), Some(refusal)) => server = server.error(refusal).autofocus(),
        _ => {}
    }
    let submit = button("Add or move")
        .button_type(ButtonType::Submit)
        .variant(ButtonVariant::Primary);
    html! {
        form method="get" action=(CONFIRM_HREF) class="flex flex-wrap items-start gap-3" {
            input type="hidden" name="action" value="add";
            div class="w-32" { (project) }
            div class="w-48" { (server) }
            div class="pt-7" { (submit) }
        }
    }
}

/// A change waiting for the member's confirmation. `environment` is the server the
/// environment's allowlist lists the project with, `None` when it does not list it: what the
/// bridge goes back to once a restart drops the override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation<'a> {
    Add {
        shortcode: &'a str,
        server: &'a str,
        online: bool,
        environment: Option<&'a str>,
    },
    Move {
        shortcode: &'a str,
        server: &'a str,
        online: bool,
        environment: Option<&'a str>,
    },
    Remove {
        shortcode: &'a str,
    },
}

/// How an add or a move ends, which the confirmation says plainly.
const RESTART: &str = "A restart drops this override (on stage at every merge to main, about twice a day)";

/// The confirmation: the question, its effect in one sentence, Confirm and Cancel. No banner.
#[must_use]
pub fn confirm(frame: &Frame<'_>, confirmation: Confirmation<'_>) -> Markup {
    let (question, action, shortcode, server) = match confirmation {
        Confirmation::Add { shortcode, server, .. } => {
            (format!("Add {shortcode} from {server}?"), "add", shortcode, Some(server))
        }
        Confirmation::Move { shortcode, server, .. } => {
            (format!("Move {shortcode} to {server}?"), "server", shortcode, Some(server))
        }
        Confirmation::Remove { shortcode } => (format!("Remove {shortcode}?"), "remove", shortcode, None),
    };
    let effect = match confirmation {
        Confirmation::Add { shortcode, server, online, environment }
        | Confirmation::Move { shortcode, server, online, environment } => {
            let then = if online {
                "replaces what is online"
            } else {
                "puts it online"
            };
            let restart = match environment {
                Some(listed) if listed == server => {
                    format!("The environment's allowlist lists {shortcode} from {server} too, so a restart keeps it.")
                }
                Some(listed) => {
                    format!("{RESTART}, and {shortcode} then comes from {listed} again.")
                }
                None => format!(
                    "{RESTART}, and the nightly run after it takes {shortcode} offline and later deletes its data."
                ),
            };
            format!("The next nightly run fetches {shortcode} from {server} and {then}. {restart}")
        }
        Confirmation::Remove { shortcode } => {
            format!(
                "The next nightly run takes {shortcode} offline and later deletes its data; a restart reverts it, \
                 and fetches {shortcode} again if it is offline by then."
            )
        }
    };
    let variant = if server.is_some() {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Danger
    };
    let submit = button("Confirm").button_type(ButtonType::Submit).variant(variant);
    let content = html! {
        div class="flex flex-col gap-4 max-w-xl py-12" {
            h1 class=(H1) { (question) }
            p { (effect) }
            form method="post" action=(OVERRIDES_HREF) class="flex items-center gap-5 mt-3" {
                input type="hidden" name="action" value=(action);
                input type="hidden" name="shortcode" value=(shortcode);
                @if let Some(server) = server {
                    input type="hidden" name="server" value=(server);
                }
                (submit)
                (link("Cancel", OVERRIDES_HREF))
            }
        }
    };
    render(frame, "Confirm override", frame.nav(), content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FRAME;

    const ON: Frame<'static> = Frame { overrides: true, path: OVERRIDES_HREF, ..FRAME };

    const ROWS: [Row<'static>; 3] = [
        Row { shortcode: "0803", server: "stage", change: None },
        Row {
            shortcode: "083C",
            server: "stage",
            change: Some(RowChange::Was("rdu-31")),
        },
        Row {
            shortcode: "0854",
            server: "rdu-31",
            change: Some(RowChange::Added),
        },
    ];

    const DIFFERENCES: [Difference<'static>; 3] = [
        Difference::Moved { shortcode: "083C", from: "rdu-31", to: "stage" },
        Difference::Added { shortcode: "0854", server: "rdu-31" },
        Difference::Removed { shortcode: "0868" },
    ];

    const TARGET: &str = "0803=stage,083C=stage,0854=rdu-31";

    fn overrides_page(page_of: impl FnOnce(Page<'static>) -> Page<'static>) -> String {
        let plain = Page {
            drift: None,
            rows: &ROWS,
            servers: &["rdu-31", "stage"],
            unchanged: false,
            refusal: None,
            form: AddForm::default(),
        };
        page(&ON, page_of(plain)).into_string()
    }

    #[test]
    fn test_the_page_has_its_title_one_h1_and_overrides_current_after_history() {
        let out = overrides_page(|page| page);
        assert!(out.contains("<title>Overrides — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains(">Overrides</h1>"), "{out}");
        let history = out.find(">History</a>").unwrap();
        let overrides = out.find(r#"aria-current="page">Overrides</a>"#).unwrap();
        assert!(history < overrides, "{out}");
        assert!(!out.contains("alert-warning"), "no banner without a drift: {out}");
    }

    #[test]
    fn test_the_allowlist_table_shows_each_project_its_change_and_a_remove_button() {
        let out = overrides_page(|page| page);
        assert!(out.contains(r#"<caption class="sr-only">Allowlist</caption>"#), "{out}");
        assert!(out.contains(r#"<span class="text-neutral-600">was rdu-31</span>"#), "{out}");
        assert!(out.contains(r#"<span class="text-neutral-600">added</span>"#), "{out}");
        for shortcode in ["0803", "083C", "0854"] {
            assert!(
                out.contains(&format!(
                    concat!(
                        r#"<form method="get" action="/vre-bridge/overrides/confirm">"#,
                        r#"<input type="hidden" name="action" value="remove">"#,
                        r#"<input type="hidden" name="shortcode" value="{sc}">"#,
                        r#"<button class="btn btn-danger btn-compact" type="submit" aria-label="Remove {sc}">"#,
                        "Remove</button></form>"
                    ),
                    sc = shortcode
                )),
                "{shortcode}: {out}"
            );
        }
    }

    #[test]
    fn test_the_add_form_sends_add_with_project_and_a_server_choice_by_get() {
        let out = overrides_page(|page| page);
        let form = &out[out.rfind(r#"<form method="get""#).unwrap()..];
        assert!(form.contains(r#"<input type="hidden" name="action" value="add">"#), "{form}");
        assert!(form.contains(r#"name="shortcode""#), "{form}");
        assert!(form.contains(r#"placeholder="0000""#), "{form}");
        assert!(form.contains(">Project</label>"), "{form}");
        assert!(form.contains(">Server</label>"), "{form}");
        assert!(form.contains(r#"<option value="rdu-31">rdu-31</option>"#), "{form}");
        assert!(form.contains(r#"<option value="stage">stage</option>"#), "{form}");
        assert!(form.contains(r#"btn btn-primary"#), "{form}");
        assert!(form.contains(">Add or move</button>"), "{form}");
    }

    #[test]
    fn test_a_refusal_is_one_danger_alert_and_the_field_at_fault_keeps_its_value_and_the_error() {
        let reason = "The server is not a fully configured one";
        let out = overrides_page(|page| Page {
            refusal: Some(reason),
            form: AddForm {
                shortcode: "0854",
                server: "nope",
                at_fault: Some(Field::Server),
            },
            ..page
        });
        assert_eq!(out.matches("alert alert-danger").count(), 1, "{out}");
        let alert_at = out.find("alert alert-danger").unwrap();
        assert!(alert_at < out.find("allowlist-h").unwrap(), "above the table: {out}");
        assert!(out.contains(r#"value="0854""#), "{out}");
        let select = &out[out.find("<select").unwrap()..];
        assert!(select[..select.find('>').unwrap()].contains(r#"aria-invalid="true""#), "{out}");
        assert!(select[..select.find('>').unwrap()].contains("autofocus"), "{out}");
        assert_eq!(out.matches(reason).count(), 2, "the alert and the field: {out}");

        let alert_only = overrides_page(|page| Page { refusal: Some("The allowlist would be empty"), ..page });
        assert!(!alert_only.contains(r#"aria-invalid="true""#), "{alert_only}");
        assert!(!alert_only.contains("autofocus"), "{alert_only}");
        for out in [&out, &alert_only] {
            assert!(out.contains("<title>Error: Overrides — DaSCH VRE Bridge</title>"), "{out}");
        }
    }

    #[test]
    fn test_nothing_changed_is_one_info_line() {
        let out = overrides_page(|page| Page { unchanged: true, ..page });
        assert!(out.contains("Nothing changed."), "{out}");
        assert_eq!(out.matches("alert alert-info").count(), 1, "{out}");
    }

    #[test]
    fn test_the_banner_names_each_difference_the_target_value_copy_and_where_to_set_it() {
        let drift = Drift { differences: DIFFERENCES.to_vec(), target: TARGET };
        let out = overrides_page(|page| Page { drift: Some(drift), ..page });
        assert_eq!(out.matches("alert alert-warning").count(), 1, "{out}");
        assert!(
            out.contains(concat!(
                "This process runs a different allowlist than its environment ",
                "(083C: rdu-31 › stage; added 0854 from rdu-31; removed 0868); a restart reverts it ",
                "and, where needed, refreshes what was moved or removed."
            )),
            "{out}"
        );
        assert!(!out.contains('→'), "{out}");
        assert!(
            out.contains(r#"<label class="field-label sr-only" for="allowlist-target">Target value of EDITOR_VRE_BRIDGE_ALLOWLIST</label>"#),
            "{out}"
        );
        let textarea = &out[out.find("<textarea").unwrap()..];
        assert!(textarea[..textarea.find('>').unwrap()].contains("readonly"), "{out}");
        assert!(textarea.contains(&format!(">{TARGET}</textarea>")), "{out}");
        assert!(out.contains(&format!(r#"data-copy-text="{TARGET}""#)), "{out}");
        assert!(
            out.contains(concat!(
                "Set as <code>EDITOR_VRE_BRIDGE_ALLOWLIST</code> in ops-deploy's <code>deposit</code> stack: ",
                "<code>host_vars/deposit-stage-01.yml</code> or <code>host_vars/deposit-prod-01.yml</code>."
            )),
            "{out}"
        );
    }

    fn confirmation(of: Confirmation<'_>) -> String {
        let frame = Frame { path: CONFIRM_HREF, ..ON };
        confirm(&frame, of).into_string()
    }

    #[test]
    fn test_each_confirmation_asks_states_its_effect_and_posts_its_change() {
        let cases = [
            (
                Confirmation::Add {
                    shortcode: "0854",
                    server: "rdu-31",
                    online: false,
                    environment: None,
                },
                "Add 0854 from rdu-31?",
                concat!(
                    "The next nightly run fetches 0854 from rdu-31 and puts it online. A restart drops this override ",
                    "(on stage at every merge to main, about twice a day), and the nightly run after it takes 0854 ",
                    "offline and later deletes its data."
                ),
                r#"<input type="hidden" name="action" value="add"><input type="hidden" name="shortcode" value="0854"><input type="hidden" name="server" value="rdu-31">"#,
                "btn btn-primary",
            ),
            (
                Confirmation::Move {
                    shortcode: "0868",
                    server: "rdu-31",
                    online: true,
                    environment: Some("stage"),
                },
                "Move 0868 to rdu-31?",
                concat!(
                    "The next nightly run fetches 0868 from rdu-31 and replaces what is online. A restart drops this ",
                    "override (on stage at every merge to main, about twice a day), and 0868 then comes from stage again."
                ),
                r#"<input type="hidden" name="action" value="server"><input type="hidden" name="shortcode" value="0868"><input type="hidden" name="server" value="rdu-31">"#,
                "btn btn-primary",
            ),
            (
                Confirmation::Move {
                    shortcode: "0868",
                    server: "rdu-31",
                    online: false,
                    environment: None,
                },
                "Move 0868 to rdu-31?",
                concat!(
                    "The next nightly run fetches 0868 from rdu-31 and puts it online. A restart drops this override ",
                    "(on stage at every merge to main, about twice a day), and the nightly run after it takes 0868 ",
                    "offline and later deletes its data."
                ),
                r#"name="action" value="server""#,
                "btn btn-primary",
            ),
            (
                Confirmation::Add {
                    shortcode: "0868",
                    server: "stage",
                    online: true,
                    environment: Some("stage"),
                },
                "Add 0868 from stage?",
                concat!(
                    "The next nightly run fetches 0868 from stage and replaces what is online. ",
                    "The environment's allowlist lists 0868 from stage too, so a restart keeps it."
                ),
                r#"name="action" value="add""#,
                "btn btn-primary",
            ),
            (
                Confirmation::Remove { shortcode: "0803" },
                "Remove 0803?",
                concat!(
                    "The next nightly run takes 0803 offline and later deletes its data; a restart reverts it, ",
                    "and fetches 0803 again if it is offline by then."
                ),
                r#"<input type="hidden" name="action" value="remove"><input type="hidden" name="shortcode" value="0803"><button"#,
                "btn btn-danger",
            ),
        ];
        for (of, question, effect, hidden, variant) in cases {
            let out = confirmation(of);
            assert!(out.contains("<title>Confirm override — DaSCH VRE Bridge</title>"), "{out}");
            assert_eq!(out.matches("<h1").count(), 1, "{out}");
            assert!(out.contains(&format!(">{question}</h1>")), "{out}");
            assert!(out.contains(&format!("<p>{effect}</p>")), "{out}");
            assert!(out.contains(r#"<form method="post" action="/vre-bridge/overrides""#), "{out}");
            assert!(out.contains(hidden), "{out}");
            assert!(
                out.contains(&format!(r#"<button class="{variant}" type="submit">Confirm</button>"#)),
                "{out}"
            );
            assert!(
                out.contains(r#"<a href="/vre-bridge/overrides" class="link ">Cancel</a>"#),
                "{out}"
            );
            assert!(out.contains(r#"aria-current="page">Overrides</a>"#), "{out}");
            assert!(!out.contains("alert-warning"), "no banner: {out}");
        }
    }
}
