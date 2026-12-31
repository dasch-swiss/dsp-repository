// Live test for `DspClient::holdings` against a real DSP stack.
//
// Compiled only with the `live` feature, which its `manual` Bazel target enables;
// `just dsp-cli-test-live` runs it. Needs DSP_TEST_SERVER and DSP_TOKEN (a
// system administrator's). NEVER log the token value.
#![cfg(feature = "live")]

use std::collections::BTreeMap;

use chrono::{Datelike, Utc};
use dsp_cli::client::DspClient;
use dsp_cli::client::http::HttpDspClient;
use dsp_cli::config::Config;

mod common;
use common::require_env;

/// Counts what is held now by joining every value to its resource. The command does not do
/// that because it is too slow on real data; the fixtures are small enough.
const CHECK: &str = r#"
PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type {
    kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue
    kb:MovingImageFileValue kb:AudioFileValue
    kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue
  }
  GRAPH ?g {
    ?r ?p ?v .
    FILTER(?p != kb:previousValue)
    FILTER NOT EXISTS { ?r kb:isDeleted true }
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?v kb:isDeleted true }
  }
} GROUP BY ?type"#;

#[test]
#[ignore = "needs a DSP stack; run with just dsp-cli-test-live"]
fn live_last_totals_equal_a_direct_count() {
    let (Some(server), Some(token)) = (require_env("DSP_TEST_SERVER"), require_env("DSP_TOKEN")) else {
        return;
    };
    let server = Config::resolve(Some(server.trim()), false)
        .expect("DSP_TEST_SERVER must be a valid server URL or shortcut")
        .server;
    let client = HttpDspClient::new().expect("failed to build HTTP client");

    let counts = client.holdings(&server, &token).expect("holdings failed");
    assert!(counts.triples > 0);
    let years = counts.by_year(Utc::now().year()).expect("counts are consistent");
    let last = years.last().expect("the fixtures hold assets");
    let totals: BTreeMap<&str, u64> = last.iter().map(|(kind, holdings)| (kind.key(), holdings.total)).collect();

    let resp = client
        .sparql_query(&server, &token, CHECK, "application/sparql-results+json", 600)
        .expect("check query failed");
    assert_eq!(resp.status, 200);
    let body: serde_json::Value = serde_json::from_slice(&resp.body).expect("JSON results");
    let mut expected: BTreeMap<&str, u64> = totals.keys().map(|kind| (*kind, 0)).collect();
    for row in body["results"]["bindings"].as_array().expect("bindings") {
        let iri = row["type"]["value"].as_str().expect("type");
        let kind = match iri.rsplit('#').next().expect("local name") {
            "StillImageFileValue" | "StillImageVectorFileValue" => "images",
            "StillImageExternalFileValue" => "external_images",
            "MovingImageFileValue" => "videos",
            "AudioFileValue" => "audios",
            "DocumentFileValue" | "TextFileValue" | "ArchiveFileValue" => "text_files",
            other => panic!("the check query counts an unexpected type: {other}"),
        };
        let n: u64 = row["n"]["value"].as_str().expect("n").parse().expect("a number");
        *expected.get_mut(kind).expect("kind") += n;
    }
    assert!(expected.values().sum::<u64>() > 0, "the check query found no assets");
    assert_eq!(totals, expected);
}
