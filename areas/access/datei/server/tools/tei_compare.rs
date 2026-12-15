//! `tei_compare` — what a read model directory serves differently from another.
//!
//! With `--baseline` and `--candidate` (read model directories, each holding
//! `{SHORTCODE}.sqlite`, a model copied from `DATEI_READ_MODEL_DIR`'s
//! `{SHORTCODE}.<n>.sqlite`) it serves
//! both in process and compares what they answer for `--shortcode` over the
//! union of their route sets
//! ([`datei_server::serve::reproduction::compare`]).
//!
//! With `--data`, `--baseline-url` and `--candidate-url` (the bases of two
//! running servers serving that directory, such as `http://127.0.0.1:8131/datei`)
//! it compares what they
//! answer over the directory's route set, each unit also with `panel=none`
//! ([`datei_server::serve::reproduction::compare_urls`]); `--timings`
//! then times those unit routes at the candidate.
//!
//! With `--dump-preview`, `--data` and `--shortcode` it writes, per unit of
//! each published view, the fragment the Configurator (dsp-incubator) preview renders to
//! `{dir}/{view}/{n}.html`
//! ([`datei_server::serve::reproduction::dump_preview`]), so two
//! binaries' dumps can be compared with `diff -r`.
//!
//! Prints the report; exits 0 when nothing differs, 1 when something does,
//! 2 when the comparison cannot be made (a directory cannot be served, a fetch
//! fails) or the dump cannot be written. A dump exits 0 after printing
//! `wrote <n> files`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgGroup, Parser};
use datei_server::serve::reproduction::{
    compare, compare_urls, dump_preview, time_routes, url_routes, CompareError, DifferenceReport, Timing,
};

#[derive(Parser)]
#[command(name = "tei_compare")]
#[command(about = "Report what a read model directory serves differently from another")]
#[command(group(ArgGroup::new("mode").required(true).args(["baseline", "baseline_url", "dump_preview"])))]
struct Args {
    /// The read model directory compared against.
    #[arg(long, requires = "candidate", conflicts_with_all = ["data", "baseline_url", "candidate_url", "timings", "dump_preview"])]
    baseline: Option<PathBuf>,

    /// The read model directory compared.
    #[arg(long, requires = "baseline")]
    candidate: Option<PathBuf>,

    /// The read model directory both servers serve, or the one dumped.
    #[arg(long)]
    data: Option<PathBuf>,

    /// The origin of the server compared against, such as
    /// `http://127.0.0.1:8131/datei`.
    #[arg(long, requires_all = ["data", "candidate_url"])]
    baseline_url: Option<String>,

    /// The origin of the server compared.
    #[arg(long, requires = "baseline_url")]
    candidate_url: Option<String>,

    /// Time every unit route at the candidate.
    #[arg(long, requires = "baseline_url")]
    timings: bool,

    /// Write the preview fragment of every unit to this directory.
    #[arg(long, requires = "data", conflicts_with_all = ["baseline_url", "candidate_url", "timings", "query"])]
    dump_preview: Option<PathBuf>,

    /// The project's Shortcode.
    #[arg(long)]
    shortcode: String,

    /// A search query whose results are compared; repeatable.
    #[arg(long)]
    query: Vec<String>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    if let Some(out) = &args.dump_preview {
        let data = args.data.as_deref().expect("clap requires --data");
        let runtime = tokio::runtime::Runtime::new().expect("a tokio runtime");
        return match runtime.block_on(dump_preview(data, &args.shortcode, out)) {
            Ok(files) => {
                println!("wrote {files} files");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Error: {e}");
                ExitCode::from(2)
            }
        };
    }
    match run(args) {
        Ok((report, timings)) => {
            print!("{report}");
            if let Some(timings) = timings {
                for timing in &timings {
                    println!("{timing}");
                }
                let over = timings.iter().filter(|t| t.over_budget()).count();
                let failed = timings.iter().filter(|t| !t.is_success()).count();
                println!("timings: {} pages, {over} over budget, {failed} not 2xx", timings.len());
            }
            if report.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::from(2)
        }
    }
}

/// The difference report and, with `--timings`, the candidate's timings.
/// The HTTP work runs outside the runtime that builds the route set.
fn run(args: Args) -> Result<(DifferenceReport, Option<Vec<Timing>>), CompareError> {
    let runtime = tokio::runtime::Runtime::new().expect("a tokio runtime");
    let (Some(data), Some(baseline), Some(candidate)) = (&args.data, &args.baseline_url, &args.candidate_url) else {
        let (Some(baseline), Some(candidate)) = (&args.baseline, &args.candidate) else {
            unreachable!("clap requires one mode");
        };
        let report = runtime.block_on(compare(baseline, candidate, &args.shortcode, &args.query))?;
        return Ok((report, None));
    };
    let routes = runtime.block_on(url_routes(data, &args.shortcode, &args.query))?;
    drop(runtime);
    let report = compare_urls(&routes, baseline, candidate)?;
    let timings = args.timings.then(|| time_routes(&routes, candidate)).transpose()?;
    Ok((report, timings))
}
