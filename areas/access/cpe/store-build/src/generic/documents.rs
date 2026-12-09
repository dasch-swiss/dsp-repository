//! Documents: when the mapping has a `documents` node, each kept resource of the class it names
//! is a document, its PDF its one representation, with the rights an image carries.

use cpe_core::remodel::{Remodel, RemodelDocuments, IMAGE_AUTHORSHIP, IMAGE_COPYRIGHT, IMAGE_LICENSE};
use cpe_ports::{File, FileLegal, Resource};

use crate::draft::Draft;
use crate::error::{BuildError, Rule};
use crate::generic::{iiif, rows, slug};
use crate::store::{PropertyRow, RepresentationRow};

/// The file of a resource of the documents class: a document whose name ends in `.pdf` and has
/// a stem.
struct Pdf<'a> {
    asset: &'a str,
    legal: &'a FileLegal,
}

impl Pdf<'_> {
    /// Who made the document: its file's authors, else the block's `authorship`.
    fn authorship(&self, documents: &RemodelDocuments) -> String {
        match self.legal.authorship.as_slice() {
            [] => documents.authorship.clone(),
            authors => authors.join(", "),
        }
    }
}

/// The file of `resource` as a [`Pdf`], or the rule it breaks.
fn pdf(resource: &Resource) -> Result<Pdf<'_>, Rule> {
    match &resource.file {
        Some(File::Document { asset, legal }) => {
            if iiif::stem(asset).is_empty() {
                Err(Rule::EmptyStem)
            } else if !asset.ends_with(".pdf") {
                Err(Rule::NotPdf)
            } else {
                Ok(Pdf { asset, legal })
            }
        }
        Some(File::StillImage { .. } | File::Audio { .. } | File::MovingImage { .. }) | None => Err(Rule::NotDocument),
    }
}

/// Reads the file of every kept resource of the documents class; a resource whose file is no
/// PDF is refused with it. This runs before the ids are made, as the images' reading does.
pub(crate) fn read(draft: &mut Draft<'_>, mapping: &Remodel, errors: &mut Vec<BuildError>) {
    let Some(documents) = &mapping.documents else {
        return;
    };
    let mut refused = Vec::new();
    for (entry, index, _) in draft.kept() {
        if index != documents.class {
            continue;
        }
        if let Err(rule) = pdf(entry.resource) {
            let iri = entry.resource.iri.as_str();
            errors.push(BuildError { rule, subject: iri.to_string(), detail: None });
            refused.push(iri);
        }
    }
    for iri in refused {
        draft.refuse(iri);
    }
}

/// The documents the build kept, by id, each with the label of its resource.
fn kept<'d>(draft: &'d Draft<'_>, documents: &RemodelDocuments) -> Vec<(&'d str, &'d str, Pdf<'d>)> {
    let mut found: Vec<_> = draft
        .entries()
        .filter(|entry| entry.is_kept() && entry.is_of(documents.class))
        .filter_map(|entry| {
            let pdf = pdf(entry.resource).ok()?;
            Some((entry.kept_id()?, entry.resource.label.as_str(), pdf))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(b.0));
    found
}

/// Refuses every kept document whose stem a URL does not carry unchanged: the asset goes into
/// the representation's URL. The subject is the resource's id.
pub(crate) fn refuse_unsafe_ids(draft: &Draft<'_>, documents: &RemodelDocuments, errors: &mut Vec<BuildError>) {
    let documents = kept(draft, documents);
    let stems = documents.iter().map(|(id, _, pdf)| (iiif::stem(pdf.asset), *id, pdf.asset));
    slug::refuse_unsafe_ids(stems, errors);
}

/// Every document's rights: who made it, who holds its copyright, where its file names them,
/// and the block's licence.
pub(crate) fn properties(draft: &Draft<'_>, documents: &RemodelDocuments) -> Vec<PropertyRow> {
    let mut found = Vec::new();
    for (id, _, pdf) in kept(draft, documents) {
        found.push(rows::text(id, IMAGE_AUTHORSHIP, &pdf.authorship(documents), None));
        if let Some(holder) = &pdf.legal.copyright_holder {
            found.push(rows::text(id, IMAGE_COPYRIGHT, holder, None));
        }
        found.push(rows::text(id, IMAGE_LICENSE, &documents.license, None));
    }
    found
}

/// One row per document, by its id: sipi's file route for its asset under the `file-base`, no
/// size, and its resource's label as its alternative text.
pub(crate) fn representations(draft: &Draft<'_>, documents: &RemodelDocuments) -> Vec<RepresentationRow> {
    kept(draft, documents)
        .into_iter()
        .map(|(id, label, pdf)| RepresentationRow {
            resource_id: id.to_string(),
            kind: "document".to_string(),
            uri: format!("{}{}/file", documents.file_base, pdf.asset),
            width: None,
            height: None,
            alt: Some(label.to_string()),
            attribution: Some(format!("{} · {}", pdf.authorship(documents), documents.license)),
            seq: 0,
        })
        .collect()
}
