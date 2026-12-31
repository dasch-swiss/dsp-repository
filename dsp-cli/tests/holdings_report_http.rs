// HTTP integration tests for `DspClient::holdings` against `HttpDspClient`.
//
// The blocking client runs on its own OS thread, never on the tokio runtime's:
// see `tests/sparql_query_http.rs`.

use dsp_cli::client::DspClient;
use dsp_cli::client::http::HttpDspClient;
use dsp_cli::diagnostic::Diagnostic;
use dsp_cli::model::{HoldingsCounts, HoldingsKind};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// Each fragment occurs in one of the four queries only.
const TRIPLES: &str = "COUNT(*)";
const ARRIVED: &str = "kb:previousValue* ?first";
const DELETED_VALUES: &str = "?v kb:isDeleted true .";
const DELETED_RESOURCES: &str = "?r kb:isDeleted true .";

fn row(kind: &str, year: &str, n: &str) -> Value {
    json!({
        "type": {"type": "uri", "value": format!("http://www.knora.org/ontology/knora-base#{kind}")},
        "year": {"type": "literal", "value": year},
        "n": {"type": "literal", "value": n},
    })
}

fn results(bindings: Vec<Value>) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"head": {"vars": []}, "results": {"bindings": bindings}}))
}

fn triples(n: &str) -> ResponseTemplate {
    results(vec![json!({"n": {"type": "literal", "value": n}})])
}

async fn answer(server: &MockServer, query: &str, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path("/admin/sparql/query"))
        .and(header("Authorization", "Bearer test-token"))
        .and(header("Accept", "application/sparql-results+json"))
        .and(body_string_contains(query))
        .respond_with(response)
        .expect(1)
        .mount(server)
        .await;
}

fn holdings(server: &MockServer) -> Result<HoldingsCounts, Diagnostic> {
    let uri = server.uri();
    std::thread::spawn(move || {
        HttpDspClient::new()
            .expect("client construction should not fail")
            .holdings(&uri, "test-token")
    })
    .join()
    .expect("blocking thread should not panic")
}

#[tokio::test]
async fn the_four_results_become_counts_per_kind_and_year() {
    let server = MockServer::start().await;
    answer(&server, TRIPLES, triples("1234567890123")).await;
    answer(
        &server,
        ARRIVED,
        results(vec![
            row("StillImageFileValue", "2025", "10"),
            row("StillImageVectorFileValue", "2025", "2"),
            row("StillImageExternalFileValue", "2025", "4"),
            row("MovingImageFileValue", "2025", "5"),
            row("AudioFileValue", "2025", "6"),
            row("DocumentFileValue", "2026", "1"),
            row("TextFileValue", "2026", "1"),
            row("ArchiveFileValue", "2026", "1"),
            row("AudioFileValue", "0", "3"),
        ]),
    )
    .await;
    answer(&server, DELETED_VALUES, results(vec![row("StillImageFileValue", "2026", "1")])).await;
    answer(
        &server,
        DELETED_RESOURCES,
        results(vec![row("StillImageFileValue", "2026", "2")]),
    )
    .await;

    let counts = holdings(&server).expect("counts");
    assert_eq!(
        counts,
        HoldingsCounts {
            triples: 1_234_567_890_123,
            arrived: [
                ((HoldingsKind::Images, Some(2025)), 12),
                ((HoldingsKind::ExternalImages, Some(2025)), 4),
                ((HoldingsKind::Videos, Some(2025)), 5),
                ((HoldingsKind::Audios, Some(2025)), 6),
                ((HoldingsKind::TextFiles, Some(2026)), 3),
                ((HoldingsKind::Audios, None), 3),
            ]
            .into(),
            deleted: [((HoldingsKind::Images, Some(2026)), 3)].into(),
        }
    );
}

/// Whatever goes wrong with one query fails the call, so that no partial count is reported.
#[tokio::test]
async fn one_bad_answer_fails_the_call() {
    let without_n = json!({"type": {"value": "http://www.knora.org/ontology/knora-base#AudioFileValue"}, "year": {"value": "2025"}});
    let cases = [
        (
            ResponseTemplate::new(400).set_body_string("Parse error: \u{1b}]0;x"),
            "HTTP 400",
        ),
        (ResponseTemplate::new(503), "503"),
        (ResponseTemplate::new(200).set_body_string("not json"), "cannot be read"),
        (results(vec![row("DDDFileValue", "2025", "1")]), "DDDFileValue"),
        (results(vec![row("AudioFileValue", "2025", "many")]), "many"),
        (results(vec![without_n]), "\"n\""),
    ];
    for (response, expected) in cases {
        let server = MockServer::start().await;
        answer(&server, TRIPLES, triples("1")).await;
        answer(&server, ARRIVED, response).await;

        match holdings(&server) {
            Err(Diagnostic::ServerError(msg)) => {
                assert!(msg.contains(expected), "expected {expected:?} in: {msg}");
                assert!(!msg.contains('\u{1b}'), "control characters are stripped: {msg:?}");
            }
            other => panic!("expected ServerError for {expected:?}, got: {other:?}"),
        }
    }
}

#[tokio::test]
async fn an_empty_triple_count_fails_the_call() {
    let server = MockServer::start().await;
    answer(&server, TRIPLES, results(vec![])).await;
    assert!(matches!(holdings(&server), Err(Diagnostic::ServerError(_))));
}
