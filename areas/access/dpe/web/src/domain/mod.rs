// dpe-web domain logic: the projects-list query/filter state (`ProjectQuery`),
// the project-list and single-project loaders, and the contributor resolver.
//
// Domain *types* live in the crates that own them — the wire contract
// (ProjectRaw, Person, Record, …) in shared-metadata, DPE's `Project` view
// model in dpe-core — and are imported directly by consumers. There is no
// re-export shim here.

pub mod contributors;
pub mod project;
pub mod projects;

pub use contributors::get_contributors;
pub use project::ProjectQuery;
pub use projects::{filter_and_paginate, get_project, list_data_languages, list_type_of_data};
