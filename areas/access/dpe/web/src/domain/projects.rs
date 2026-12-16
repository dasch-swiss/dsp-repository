// Project-list domain helpers.
//
// Plain synchronous reads of the corpus's project cache, called directly from
// page handlers and the SSE fragment handler.

use dpe_core::{Corpus, Page, Project};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub fn list_type_of_data(corpus: &'static Corpus) -> Vec<String> {
    use std::collections::HashSet;

    let mut types: HashSet<String> = HashSet::new();
    for project in corpus.all_projects() {
        if let Some(t) = &project.type_of_data {
            types.extend(t.iter().cloned());
        }
    }
    let mut result: Vec<String> = types.into_iter().collect();
    result.sort();
    result
}

pub fn list_data_languages(corpus: &'static Corpus) -> Vec<(String, String)> {
    use std::collections::HashSet;

    use dpe_core::language_display_name;

    let mut codes: HashSet<String> = HashSet::new();
    for project in corpus.all_projects() {
        if let Some(langs) = &project.data_language {
            for lang in langs {
                codes.insert(lang.clone());
            }
        }
    }
    let mut result: Vec<(String, String)> = codes
        .into_iter()
        .map(|code| {
            let display = language_display_name(&code).to_string();
            (code, display)
        })
        .collect();
    result.sort_by(|a, b| a.1.cmp(&b.1));
    result
}

#[allow(clippy::too_many_arguments)]
pub fn list_projects(
    ongoing: Option<bool>,
    finished: Option<bool>,
    search: Option<String>,
    page: Option<i32>,
    page_size: Option<i32>,
    type_of_data: Option<String>,
    data_language: Option<String>,
    access_rights: Option<String>,
    corpus: &'static Corpus,
) -> Page {
    use super::project::ProjectQuery;

    let query = ProjectQuery {
        ongoing,
        finished,
        search,
        page,
        type_of_data,
        data_language,
        access_rights,
    };

    filter_and_paginate(corpus.all_projects(), &query, page_size)
}

pub fn filter_and_paginate(projects: &[Project], query: &super::project::ProjectQuery, page_size: Option<i32>) -> Page {
    use shared_metadata::{AccessRightsType, ProjectStatus};

    let items_per_page = page_size.unwrap_or(9).clamp(1, 100) as usize;
    let search = fold(&query.search());
    let type_of_data_filter = query.type_of_data();
    let data_language_filter = query.data_language();
    let access_rights_filter = query.access_rights();

    let filtered_projects: Vec<&Project> = projects
        .iter()
        .filter(|project| {
            let is_ongoing = project.status == ProjectStatus::Ongoing;
            let is_finished = project.status == ProjectStatus::Finished;
            let status_match = match (query.ongoing, query.finished) {
                (None, None) => true,
                _ => (query.ongoing() && is_ongoing) || (query.finished() && is_finished),
            };

            let search_match = if search.is_empty() {
                true
            } else {
                let field_matches = |text: &str| fold(text).contains(&search);
                field_matches(&project.name)
                    || field_matches(&project.short_description)
                    || field_matches(&project.shortcode)
                    || field_matches(project.status.as_str())
                    || project
                        .alternative_names
                        .iter()
                        .flatten()
                        .flat_map(|names| names.values())
                        .any(|name| field_matches(name))
            };

            let type_match = if type_of_data_filter.is_empty() {
                true
            } else {
                project
                    .type_of_data
                    .as_ref()
                    .map(|types| types.iter().any(|t| type_of_data_filter.contains(t)))
                    .unwrap_or(false)
            };

            let language_match = if data_language_filter.is_empty() {
                true
            } else {
                project
                    .data_language
                    .as_ref()
                    .map(|langs| langs.iter().any(|lang| data_language_filter.contains(lang)))
                    .unwrap_or(false)
            };

            let access_rights_match = if access_rights_filter.is_empty() {
                true
            } else {
                let label = match project.access_rights.access_rights {
                    AccessRightsType::FullOpenAccess => "Full Open Access",
                    AccessRightsType::OpenAccessWithRestrictions => "Open Access with Restrictions",
                    AccessRightsType::EmbargoedAccess => "Embargoed Access",
                    AccessRightsType::MetadataOnlyAccess => "Metadata only Access",
                };
                access_rights_filter.iter().any(|f| f == label)
            };

            status_match && search_match && type_match && language_match && access_rights_match
        })
        .collect();

    // Pre-compute lowercase sort keys to avoid O(n log n) String allocations in the comparator.
    let mut keyed: Vec<(String, &Project)> = filtered_projects.iter().map(|p| (p.name.to_lowercase(), *p)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    let filtered_projects: Vec<&Project> = keyed.into_iter().map(|(_, p)| p).collect();

    let total_items = filtered_projects.len() as i32;
    let nr_pages = (filtered_projects.len()).div_ceil(items_per_page).max(1) as i32;

    let page_index = (query.page() - 1).max(0) as usize;
    let start_idx = page_index.saturating_mul(items_per_page).min(filtered_projects.len());
    let end_idx = start_idx.saturating_add(items_per_page).min(filtered_projects.len());

    let items: Vec<Project> = filtered_projects[start_idx..end_idx].iter().map(|p| (*p).clone()).collect();

    Page { items, nr_pages, total_items }
}

/// `text` as the project search compares it: lower case, canonical decomposition (NFD), combining
/// marks dropped, so "Reisbüchlein" and "reisbuchlein" fold alike. The query and every searched
/// field must both go through it. Letters without a canonical decomposition ("ß", "ø", "æ") are
/// not folded to ASCII, so "strasse" does not find "Straße".
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect()
}

pub fn get_project(shortcode: &str, corpus: &'static Corpus) -> Option<Project> {
    use std::fs;
    use std::path::PathBuf;

    use dpe_core::CollectionRef;

    // Look up the base project from the in-memory cache — case-insensitive,
    // so e.g. /dpe/projects/080c resolves to the project stored as 080C.
    let base = corpus.project_by_shortcode(shortcode)?;
    let mut project = base.clone();
    let canonical_shortcode = project.shortcode.clone();

    // Resolve clusters from the in-memory cache (reverse lookup). Compare
    // case-insensitively so cluster files referencing a different case still
    // resolve to the same project.
    project.clusters = corpus.clusters_for_shortcode(&canonical_shortcode);

    let data_path = PathBuf::from(corpus.data_dir());
    let collections_dir = data_path.join("collections");
    project.collections = project
        .collection_ids
        .iter()
        .filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter_map(|id| {
            let path = collections_dir.join(format!("{}.json", id));
            fs::read_to_string(&path)
                .ok()
                .and_then(|json: String| serde_json::from_str::<CollectionRef>(&json).ok())
        })
        .collect();

    Some(project)
}

#[cfg(test)]
mod tests {
    use dpe_core::Project;
    use shared_metadata::utils::Multilingual;
    use shared_metadata::{AccessRights, AccessRightsType, Attribution, Funding, ProjectStatus};

    use super::super::project::ProjectQuery;
    use super::filter_and_paginate;

    fn make_project(
        name: &str,
        shortcode: &str,
        status: ProjectStatus,
        type_of_data: Option<Vec<&str>>,
        data_language: Option<Vec<&str>>,
        access_rights: AccessRightsType,
    ) -> Project {
        let data_language = data_language.map(|langs| langs.into_iter().map(|l| l.to_string()).collect());
        Project {
            id: shortcode.to_string(),
            pid: format!("pid-{shortcode}"),
            name: name.to_string(),
            shortcode: shortcode.to_string(),
            official_name: name.to_string(),
            status,
            short_description: format!("desc of {name}"),
            description: Multilingual::new(),
            start_date: "2020-01-01".to_string(),
            end_date: "2021-01-01".to_string(),
            url: None,
            secondary_url: None,
            how_to_cite: name.to_string(),
            access_rights: AccessRights { access_rights, embargo_date: None },
            legal_info: vec![],
            data_management_plan: None,
            data_publication_year: None,
            type_of_data: type_of_data.map(|v| v.into_iter().map(str::to_string).collect()),
            data_language,
            clusters: vec![],
            collections: vec![],
            collection_ids: vec![],
            records: None,
            keywords: vec![],
            disciplines: vec![],
            temporal_coverage: vec![],
            spatial_coverage: vec![],
            attributions: vec![Attribution {
                contributor: "person-1".to_string(),
                contributor_type: vec!["Author".to_string()],
            }],
            abstract_text: None,
            contact_point: None,
            publications: None,
            funding: Funding::Text("None".to_string()),
            alternative_names: None,
            documentation_material: None,
            provenance: None,
            additional_material: None,
            image_credit: None,
        }
    }

    fn default_project(name: &str) -> Project {
        make_project(name, name, ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess)
    }

    fn empty_query() -> ProjectQuery {
        ProjectQuery::default()
    }

    // --- status filtering ---

    #[test]
    fn no_status_filter_returns_all() {
        let projects = vec![
            make_project("A", "A", ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess),
            make_project("B", "B", ProjectStatus::Finished, None, None, AccessRightsType::FullOpenAccess),
        ];
        let page = filter_and_paginate(&projects, &empty_query(), None);
        assert_eq!(page.total_items, 2);
    }

    #[test]
    fn ongoing_filter_returns_only_ongoing() {
        let projects = vec![
            make_project("A", "A", ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess),
            make_project("B", "B", ProjectStatus::Finished, None, None, AccessRightsType::FullOpenAccess),
        ];
        let query = ProjectQuery { ongoing: Some(true), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "A");
    }

    #[test]
    fn finished_filter_returns_only_finished() {
        let projects = vec![
            make_project("A", "A", ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess),
            make_project("B", "B", ProjectStatus::Finished, None, None, AccessRightsType::FullOpenAccess),
        ];
        let query = ProjectQuery { finished: Some(true), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "B");
    }

    #[test]
    fn both_status_flags_returns_all() {
        let projects = vec![
            make_project("A", "A", ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess),
            make_project("B", "B", ProjectStatus::Finished, None, None, AccessRightsType::FullOpenAccess),
        ];
        let query = ProjectQuery {
            ongoing: Some(true),
            finished: Some(true),
            ..Default::default()
        };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 2);
    }

    // --- search filtering ---

    #[test]
    fn search_matches_name() {
        let projects = vec![default_project("Alpha"), default_project("Beta")];
        let query = ProjectQuery { search: Some("alph".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "Alpha");
    }

    #[test]
    fn search_is_case_insensitive() {
        let projects = vec![default_project("Alpha")];
        let query = ProjectQuery { search: Some("ALPHA".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
    }

    #[test]
    fn search_matches_shortcode() {
        let projects = vec![
            make_project(
                "Project One",
                "SC01",
                ProjectStatus::Ongoing,
                None,
                None,
                AccessRightsType::FullOpenAccess,
            ),
            make_project(
                "Project Two",
                "SC02",
                ProjectStatus::Ongoing,
                None,
                None,
                AccessRightsType::FullOpenAccess,
            ),
        ];
        let query = ProjectQuery { search: Some("sc01".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].shortcode, "SC01");
    }

    #[test]
    fn search_matches_short_description() {
        let projects = vec![default_project("Alpha")];
        let query = ProjectQuery {
            search: Some("desc of alpha".to_string()),
            ..Default::default()
        };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
    }

    #[test]
    fn search_matches_alternative_name() {
        let mut alpha = default_project("Alpha");
        alpha.alternative_names = Some(vec![Multilingual::from([("en".to_string(), "Proto4DigEd".to_string())])]);
        let projects = vec![alpha, default_project("Beta")];
        let query = ProjectQuery { search: Some("proto4dig".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "Alpha");
    }

    #[test]
    fn search_matches_alternative_name_in_any_language() {
        let mut alpha = default_project("Alpha");
        alpha.alternative_names = Some(vec![
            Multilingual::from([("en".to_string(), "Short".to_string())]),
            Multilingual::from([
                ("de".to_string(), "Reisebericht".to_string()),
                ("fr".to_string(), "Récit".to_string()),
            ]),
        ]);
        let projects = vec![alpha, default_project("Beta")];
        let query = ProjectQuery {
            search: Some("reisebericht".to_string()),
            ..Default::default()
        };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "Alpha");
    }

    #[test]
    fn search_query_without_accents_matches_accented_field() {
        let projects = vec![default_project("Reisbüchlein"), default_project("Beta")];
        let query = ProjectQuery {
            search: Some("reisbuchlein".to_string()),
            ..Default::default()
        };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "Reisbüchlein");
    }

    #[test]
    fn search_accented_query_matches_unaccented_field() {
        let mut alpha = default_project("Alpha");
        alpha.short_description = "Editer les textes".to_string();
        let projects = vec![alpha, default_project("Beta")];
        let query = ProjectQuery { search: Some("ÉDITER".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "Alpha");
    }

    #[test]
    fn search_accented_query_matches_accented_alternative_name() {
        let mut alpha = default_project("Alpha");
        alpha.alternative_names = Some(vec![Multilingual::from([("fr".to_string(), "Éditer".to_string())])]);
        let projects = vec![alpha];
        let query = ProjectQuery { search: Some("editer".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
    }

    #[test]
    fn search_decomposed_query_matches_precomposed_field() {
        let projects = vec![default_project("Reisbüchlein")];
        let query = ProjectQuery {
            search: Some("Reisbu\u{308}chlein".to_string()),
            ..Default::default()
        };
        assert_eq!(filter_and_paginate(&projects, &query, None).total_items, 1);
    }

    #[test]
    fn search_does_not_fold_letters_without_a_decomposition() {
        let projects = vec![default_project("Straße")];
        let query = ProjectQuery { search: Some("strasse".to_string()), ..Default::default() };
        assert_eq!(filter_and_paginate(&projects, &query, None).total_items, 0);
    }

    #[test]
    fn search_without_alternative_names_matches_name_only() {
        let projects = vec![default_project("Alpha")];
        assert!(projects[0].alternative_names.is_none());
        let hit = ProjectQuery { search: Some("alpha".to_string()), ..Default::default() };
        assert_eq!(filter_and_paginate(&projects, &hit, None).total_items, 1);
        let miss = ProjectQuery { search: Some("proto4dig".to_string()), ..Default::default() };
        assert_eq!(filter_and_paginate(&projects, &miss, None).total_items, 0);
    }

    #[test]
    fn search_no_match_returns_empty() {
        let projects = vec![default_project("Alpha"), default_project("Beta")];
        let query = ProjectQuery { search: Some("xyz".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 0);
        assert_eq!(page.items.len(), 0);
    }

    // --- type_of_data filtering ---

    #[test]
    fn type_of_data_filter_matches() {
        let projects = vec![
            make_project(
                "A",
                "A",
                ProjectStatus::Ongoing,
                Some(vec!["Text"]),
                None,
                AccessRightsType::FullOpenAccess,
            ),
            make_project(
                "B",
                "B",
                ProjectStatus::Ongoing,
                Some(vec!["Image"]),
                None,
                AccessRightsType::FullOpenAccess,
            ),
            make_project("C", "C", ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess),
        ];
        let query = ProjectQuery { type_of_data: Some("Text".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "A");
    }

    #[test]
    fn type_of_data_filter_multi_value() {
        let projects = vec![
            make_project(
                "A",
                "A",
                ProjectStatus::Ongoing,
                Some(vec!["Text"]),
                None,
                AccessRightsType::FullOpenAccess,
            ),
            make_project(
                "B",
                "B",
                ProjectStatus::Ongoing,
                Some(vec!["Image"]),
                None,
                AccessRightsType::FullOpenAccess,
            ),
            make_project("C", "C", ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess),
        ];
        let query = ProjectQuery {
            type_of_data: Some("Text,Image".to_string()),
            ..Default::default()
        };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 2);
    }

    // --- data_language filtering ---

    #[test]
    fn data_language_filter_matches() {
        let projects = vec![
            make_project(
                "A",
                "A",
                ProjectStatus::Ongoing,
                None,
                Some(vec!["en"]),
                AccessRightsType::FullOpenAccess,
            ),
            make_project(
                "B",
                "B",
                ProjectStatus::Ongoing,
                None,
                Some(vec!["fr"]),
                AccessRightsType::FullOpenAccess,
            ),
        ];
        let query = ProjectQuery { data_language: Some("en".to_string()), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "A");
    }

    // --- access_rights filtering ---

    #[test]
    fn access_rights_filter_matches() {
        let projects = vec![
            make_project("A", "A", ProjectStatus::Ongoing, None, None, AccessRightsType::FullOpenAccess),
            make_project(
                "B",
                "B",
                ProjectStatus::Ongoing,
                None,
                None,
                AccessRightsType::OpenAccessWithRestrictions,
            ),
        ];
        let query = ProjectQuery {
            access_rights: Some("Full Open Access".to_string()),
            ..Default::default()
        };
        let page = filter_and_paginate(&projects, &query, None);
        assert_eq!(page.total_items, 1);
        assert_eq!(page.items[0].name, "A");
    }

    // --- sorting ---

    #[test]
    fn results_sorted_alphabetically_case_insensitive() {
        let projects = vec![
            default_project("Zebra"),
            default_project("apple"),
            default_project("Mango"),
        ];
        let page = filter_and_paginate(&projects, &empty_query(), None);
        let names: Vec<&str> = page.items.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["apple", "Mango", "Zebra"]);
    }

    // --- pagination ---

    #[test]
    fn pagination_first_page() {
        let projects: Vec<Project> = (0..20).map(|i| default_project(&format!("P{i:02}"))).collect();
        let page = filter_and_paginate(&projects, &empty_query(), Some(5));
        assert_eq!(page.items.len(), 5);
        assert_eq!(page.total_items, 20);
        assert_eq!(page.nr_pages, 4);
    }

    #[test]
    fn pagination_second_page() {
        let projects: Vec<Project> = (0..20).map(|i| default_project(&format!("P{i:02}"))).collect();
        let query = ProjectQuery { page: Some(2), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, Some(5));
        assert_eq!(page.items.len(), 5);
        assert_eq!(page.total_items, 20);
    }

    #[test]
    fn pagination_last_partial_page() {
        let projects: Vec<Project> = (0..11).map(|i| default_project(&format!("P{i:02}"))).collect();
        let query = ProjectQuery { page: Some(2), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, Some(5));
        assert_eq!(page.items.len(), 5);
        let query3 = ProjectQuery { page: Some(3), ..Default::default() };
        let page3 = filter_and_paginate(&projects, &query3, Some(5));
        assert_eq!(page3.items.len(), 1);
        assert_eq!(page3.total_items, 11);
        assert_eq!(page3.nr_pages, 3);
    }

    #[test]
    fn pagination_past_the_last_page_is_empty() {
        let projects: Vec<Project> = (0..20).map(|i| default_project(&format!("P{i:02}"))).collect();
        let query = ProjectQuery { page: Some(9999), ..Default::default() };
        let page = filter_and_paginate(&projects, &query, Some(5));
        assert!(page.items.is_empty());
        assert_eq!(page.total_items, 20);
        assert_eq!(page.nr_pages, 4);
    }

    #[test]
    fn pagination_past_the_end_of_an_empty_match_is_empty() {
        let projects = vec![default_project("Alpha")];
        let query = ProjectQuery {
            search: Some("zzzzqq".to_string()),
            page: Some(3),
            ..Default::default()
        };
        let page = filter_and_paginate(&projects, &query, None);
        assert!(page.items.is_empty());
        assert_eq!(page.total_items, 0);
        assert_eq!(page.nr_pages, 1);
    }

    #[test]
    fn empty_result_has_one_page() {
        let page = filter_and_paginate(&[], &empty_query(), None);
        assert_eq!(page.total_items, 0);
        assert_eq!(page.nr_pages, 1);
        assert_eq!(page.items.len(), 0);
    }

    // --- to_query_string ---

    #[test]
    fn to_query_string_empty() {
        assert_eq!(empty_query().to_query_string(), "");
    }

    #[test]
    fn to_query_string_with_search() {
        let q = ProjectQuery {
            search: Some("hello world".to_string()),
            ..Default::default()
        };
        let qs = q.to_query_string();
        assert!(qs.contains("search=hello%20world"));
    }

    #[test]
    fn to_query_string_page_1_omitted() {
        let q = ProjectQuery { page: Some(1), ..Default::default() };
        assert_eq!(q.to_query_string(), "");
    }

    #[test]
    fn to_query_string_page_2_included() {
        let q = ProjectQuery { page: Some(2), ..Default::default() };
        let qs = q.to_query_string();
        assert!(qs.contains("page=2"), "got: {qs}");
    }
}
