//! DPE's store: what DPE answers through another capability's port. [`DpeProjectNames`] answers
//! DaTEI's `ProjectNames` from DPE's project metadata (ADR-0003, ADR-0009).

use datei_ports::{ProjectNames, Shortcode};
use dpe_core::ProjectRepository;

/// DaTEI's name port over DPE's project metadata: a project's name is its DPE record's `name`.
/// A shortcode DPE holds no record of, or one whose name is empty, has none, and DaTEI shows the
/// shortcode.
pub struct DpeProjectNames<R> {
    repository: R,
}

impl<R: ProjectRepository> DpeProjectNames<R> {
    pub fn new(repository: R) -> Self {
        Self { repository }
    }
}

impl<R: ProjectRepository + Send + Sync> ProjectNames for DpeProjectNames<R> {
    fn name(&self, shortcode: &Shortcode) -> Option<String> {
        self.repository
            .get_by_shortcode(shortcode.as_str())
            .map(|project| project.name.trim())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use dpe_core::{Corpus, CorpusSettings, FsProjectRepository};

    use super::*;

    fn names() -> DpeProjectNames<FsProjectRepository> {
        let corpus: &'static Corpus = Box::leak(Box::new(Corpus::new(CorpusSettings {
            data_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../server/data").to_string(),
            public_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../public").to_string(),
            ark_resolver_base_url: None,
        })));
        DpeProjectNames::new(FsProjectRepository::new(corpus))
    }

    #[test]
    fn test_names_pass_the_name_contract_over_the_committed_corpus() {
        let failures = datei_ports_fake::contract::check_names(
            &names(),
            &"0803".parse().expect("a shortcode"),
            "Die Bilderfolgen der Basler Frühdrucke: Spätmittelalterliche Didaxe als Bild-Text-Lektüre",
            &"0FFF".parse().expect("a shortcode"),
        );

        assert!(failures.is_empty(), "{failures:#?}");
    }
}
