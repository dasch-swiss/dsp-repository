//! The queries behind `dsp vre holdings report` and the reading of their results.

use std::collections::HashMap;

use crate::client::sparql::SparqlResponse;
use crate::diagnostic::Diagnostic;
use crate::model::{HoldingsCounts, HoldingsKind, YearCounts};
use crate::util::text::{sanitise_and_cap, sanitise_bytes_for_prose};

pub(super) const ACCEPT: &str = "application/sparql-results+json";

const TRIPLES: &str = "SELECT (COUNT(*) AS ?n) WHERE { GRAPH ?g { ?s ?p ?o } }";

/// Current versions, dated by their first version. Year 0 stands for a missing date.
const ARRIVED: &str = r#"PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type ?year (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type {
    kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue
    kb:MovingImageFileValue kb:AudioFileValue
    kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue
  }
  GRAPH ?g {
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?newer kb:previousValue ?v }
    ?v kb:previousValue* ?first .
    FILTER NOT EXISTS { ?first kb:previousValue ?older }
    OPTIONAL { ?first kb:valueCreationDate ?d }
  }
  BIND(COALESCE(YEAR(?d), 0) AS ?year)
} GROUP BY ?type ?year ORDER BY ?type ?year"#;

/// Values that are themselves marked as deleted.
const DELETED_VALUES: &str = r#"PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type ?year (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type {
    kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue
    kb:MovingImageFileValue kb:AudioFileValue
    kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue
  }
  GRAPH ?g {
    ?v kb:isDeleted true .
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?newer kb:previousValue ?v }
    OPTIONAL { ?v kb:deleteDate ?d }
  }
  BIND(COALESCE(YEAR(?d), 0) AS ?year)
} GROUP BY ?type ?year ORDER BY ?type ?year"#;

/// Values of deleted resources. Only the resource is marked then, and values that
/// are marked themselves are left to [`DELETED_VALUES`]. Joining a value to its
/// resource is fast enough only because it starts from the deleted resources.
const DELETED_RESOURCES: &str = r#"PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type ?year (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type {
    kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue
    kb:MovingImageFileValue kb:AudioFileValue
    kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue
  }
  GRAPH ?g {
    ?r kb:isDeleted true .
    ?r ?p ?v .
    FILTER(?p != kb:previousValue)
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?v kb:isDeleted true }
    OPTIONAL { ?r kb:deleteDate ?d }
  }
  BIND(COALESCE(YEAR(?d), 0) AS ?year)
} GROUP BY ?type ?year ORDER BY ?type ?year"#;

/// Count the holdings, sending each query through `send`. The first failure ends it.
pub(super) fn count(send: impl Fn(&str) -> Result<SparqlResponse, Diagnostic>) -> Result<HoldingsCounts, Diagnostic> {
    let rows = |query: &str| parse_rows(&send(query)?);

    let triples = match rows(TRIPLES)?.as_slice() {
        [row] => number(row, "n")?,
        other => return Err(unexpected(&format!("{} rows for the number of triples", other.len()))),
    };
    let arrived = year_counts(&[rows(ARRIVED)?])?;
    let deleted = year_counts(&[rows(DELETED_VALUES)?, rows(DELETED_RESOURCES)?])?;
    Ok(HoldingsCounts { triples, arrived, deleted })
}

#[derive(serde::Deserialize)]
struct ResultsDto {
    results: BindingsDto,
}

#[derive(serde::Deserialize)]
struct BindingsDto {
    bindings: Vec<RowDto>,
}

type RowDto = HashMap<String, TermDto>;

#[derive(serde::Deserialize)]
struct TermDto {
    value: String,
}

/// `send` maps DSP-API's own failures, but relays any other status as `Ok`.
fn parse_rows(resp: &SparqlResponse) -> Result<Vec<RowDto>, Diagnostic> {
    if !(200..300).contains(&resp.status) {
        return Err(Diagnostic::ServerError(format!(
            "the server rejected a holdings query (HTTP {}): {}",
            resp.status,
            sanitise_bytes_for_prose(&resp.body)
        )));
    }
    serde_json::from_slice::<ResultsDto>(&resp.body)
        .map(|dto| dto.results.bindings)
        .map_err(|e| unexpected(&format!("a result that cannot be read ({e})")))
}

fn year_counts(results: &[Vec<RowDto>]) -> Result<YearCounts, Diagnostic> {
    let mut counts = YearCounts::new();
    for row in results.iter().flatten() {
        let kind = kind(term(row, "type")?)?;
        let year = match number::<i32>(row, "year")? {
            0 => None,
            year => Some(year),
        };
        let sum = counts.entry((kind, year)).or_default();
        *sum = sum
            .checked_add(number(row, "n")?)
            .ok_or_else(|| unexpected("counts too large to add up"))?;
    }
    Ok(counts)
}

fn kind(iri: &str) -> Result<HoldingsKind, Diagnostic> {
    match iri.strip_prefix("http://www.knora.org/ontology/knora-base#") {
        Some("StillImageFileValue" | "StillImageVectorFileValue") => Ok(HoldingsKind::Images),
        Some("StillImageExternalFileValue") => Ok(HoldingsKind::ExternalImages),
        Some("MovingImageFileValue") => Ok(HoldingsKind::Videos),
        Some("AudioFileValue") => Ok(HoldingsKind::Audios),
        Some("DocumentFileValue" | "TextFileValue" | "ArchiveFileValue") => Ok(HoldingsKind::TextFiles),
        _ => Err(unexpected(&format!("the unknown asset type {}", sanitise_and_cap(iri)))),
    }
}

fn number<T: std::str::FromStr>(row: &RowDto, name: &str) -> Result<T, Diagnostic> {
    let value = term(row, name)?;
    value
        .parse()
        .map_err(|_| unexpected(&format!("\"{}\" where a number belongs", sanitise_and_cap(value))))
}

fn term<'a>(row: &'a RowDto, name: &str) -> Result<&'a str, Diagnostic> {
    row.get(name)
        .map(|term| term.value.as_str())
        .ok_or_else(|| unexpected(&format!("a result without \"{name}\"")))
}

fn unexpected(what: &str) -> Diagnostic {
    Diagnostic::ServerError(format!("the server answered a holdings query with {what}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types(query: &str) -> Vec<&str> {
        let (_, rest) = query.split_once("VALUES ?type {").expect("a list of types");
        let (list, _) = rest.split_once('}').expect("the end of the list");
        list.split_whitespace().collect()
    }

    /// A type that is missing from a deletion query would stay in the totals after its deletion.
    #[test]
    fn the_queries_count_the_same_types_and_each_has_a_kind() {
        let counted = types(ARRIVED);
        assert_eq!(types(DELETED_VALUES), counted);
        assert_eq!(types(DELETED_RESOURCES), counted);
        for name in counted {
            kind(&name.replace("kb:", "http://www.knora.org/ontology/knora-base#")).expect("a kind");
        }
    }
}
