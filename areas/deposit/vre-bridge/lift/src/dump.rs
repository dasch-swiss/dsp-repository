//! Load a `dsp vre project dump` (bagit-zip, unzipped): the data graph straight
//! into the lift's [`Index`], everything else, in effect the project's ontology
//! graphs, into an in-memory Oxigraph store.
//!
//! The data graph is the bulk of a dump and the lift reads it only through the
//! index, so it is streamed from `data.nq` into the index and never held in a
//! store as well, which would hold the bulk of the dump twice.
//!
//! The admin and permission graphs are deliberately *not* loaded: they carry
//! users/groups/permissions, which the archive sheds.

use std::collections::BTreeSet;
use std::error::Error;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use oxigraph::io::{RdfFormat, RdfParseError, RdfParser};
use oxigraph::model::{GraphName, GraphNameRef, NamedNode, NamedOrBlankNode};
use oxigraph::store::{LoaderError, Store};

use crate::snapshot::index::Index;

#[cfg_attr(test, derive(Clone))]
pub struct Dump {
    /// Every loaded graph but the data graph.
    pub store: Store,
    /// `http://www.knora.org/data/<shortcode>/<name>`
    pub data_graph: NamedNode,
    /// All project ontology graphs (beol carries 4). Sorted by IRI.
    pub ontology_graphs: Vec<NamedNode>,
    /// The data graph, by subject.
    pub(crate) data: Index,
}

impl Dump {
    /// Load `<dump_dir>/data/rdf/data.nq` plus every `ontology-*.nq`.
    /// admin.nq / permission.nq are deliberately skipped (shed by the archive).
    /// Fails like [`Dump::from_store`] unless there is exactly one `/data/` graph.
    pub fn load(dump_dir: &Path) -> Result<Dump, Box<dyn Error>> {
        let store = Store::new()?;
        let mut data = Index::builder();
        let mut data_graphs: BTreeSet<NamedNode> = BTreeSet::new();
        let rdf_dir = dump_dir.join("data").join("rdf");
        let mut loaded = 0usize;
        for entry in std::fs::read_dir(&rdf_dir)? {
            let path = entry?.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if name == "data.nq" {
                let reader = BufReader::new(File::open(&path)?);
                // Blank nodes renamed as `Store::load_from_reader` renames them.
                let quads = RdfParser::from_format(RdfFormat::NQuads)
                    .rename_blank_nodes()
                    .for_reader(reader);
                for quad in quads {
                    let quad = quad.map_err(|e| format!("loading {}: {}", path.display(), parse_error(&e)))?;
                    match &quad.graph_name {
                        GraphName::NamedNode(g) if is_data_graph(g) => {
                            if !data_graphs.contains(g) {
                                data_graphs.insert(g.clone());
                            }
                            // Two data graphs land in one index; `assemble` then fails.
                            data.add(quad.subject, quad.predicate, quad.object);
                        }
                        _ => {
                            store.insert(quad.as_ref())?;
                        }
                    }
                }
                loaded += 1;
            } else if name.starts_with("ontology-") && name.ends_with(".nq") {
                let reader = BufReader::new(File::open(&path)?);
                store
                    .load_from_reader(RdfFormat::NQuads, reader)
                    .map_err(|e| format!("loading {}: {}", path.display(), load_error(&e)))?;
                loaded += 1;
            }
        }
        if loaded == 0 {
            return Err(format!("no data.nq/ontology-*.nq under {}", rdf_dir.display()).into());
        }
        Dump::assemble(store, data, data_graphs)
    }

    /// Locate the data and ontology graphs of an already-loaded store, and move
    /// the data graph into the index. Fails unless there is exactly one `/data/`
    /// graph: with several, which one a subcommand read would depend on the
    /// store's iteration order. Tests build their dumps with it.
    #[cfg(test)]
    pub fn from_store(store: Store) -> Result<Dump, Box<dyn Error>> {
        Dump::assemble(store, Index::builder(), BTreeSet::new())
    }

    /// `data` holds the quads of `streamed`, the data graphs met while streaming;
    /// `store` every other quad.
    fn assemble(store: Store, mut data: Index, streamed: BTreeSet<NamedNode>) -> Result<Dump, Box<dyn Error>> {
        let mut data_graphs = streamed;
        let mut ontology_graphs: Vec<NamedNode> = Vec::new();
        for g in store.named_graphs() {
            if let NamedOrBlankNode::NamedNode(graph) = g? {
                if is_data_graph(&graph) {
                    data_graphs.insert(graph);
                } else if graph.as_str().contains("/ontology/") && !graph.as_str().contains("knora-base") {
                    ontology_graphs.push(graph);
                }
            }
        }
        ontology_graphs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        if data_graphs.len() > 1 {
            let names: Vec<&str> = data_graphs.iter().map(NamedNode::as_str).collect();
            return Err(format!("more than one /data/ named graph in dump: {}", names.join(", ")).into());
        }
        let data_graph = data_graphs.pop_first().ok_or("no /data/ named graph found in dump")?;
        if ontology_graphs.is_empty() {
            return Err("no project /ontology/ named graph found".into());
        }
        // A data graph the store holds (a fixture's, or one in an ontology file) moves into the
        // index.
        let graph = GraphNameRef::NamedNode(data_graph.as_ref());
        for quad in store.quads_for_pattern(None, None, None, Some(graph)) {
            let quad = quad?;
            data.add(quad.subject, quad.predicate, quad.object);
        }
        store.clear_graph(graph)?;

        Ok(Dump { store, data_graph, ontology_graphs, data: data.finish() })
    }
}

fn is_data_graph(graph: &NamedNode) -> bool {
    graph.as_str().contains("/data/")
}

/// A load error as its kind and, for a syntax error, its line: oxigraph's own text can quote
/// the dump's content, which may not reach a log.
fn load_error(e: &LoaderError) -> String {
    match e {
        LoaderError::Parsing(e) => parse_error(e),
        LoaderError::Storage(_) => "storage error".to_owned(),
        _ => "load error".to_owned(),
    }
}

fn parse_error(e: &RdfParseError) -> String {
    match e {
        RdfParseError::Syntax(syntax) => match syntax.location() {
            Some(at) => format!("syntax error at line {}", at.start.line + 1),
            None => "syntax error".to_owned(),
        },
        RdfParseError::Io(io) => format!("read error: {}", io.kind()),
    }
}

#[cfg(test)]
mod tests {
    use oxigraph::model::{GraphName, Literal, Quad};

    use super::*;
    use crate::model::nn;
    use crate::test_support::TempDir;

    const DATA_NQ: &str = "<http://rdfh.ch/0803/A> <http://www.w3.org/2000/01/rdf-schema#label> \"a\" <http://www.knora.org/data/0803/incunabula> .\n";
    const ONTO_NQ: &str = "<http://www.knora.org/ontology/0803/incunabula#Page> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2002/07/owl#Class> <http://www.knora.org/ontology/0803/incunabula> .\n";
    /// A valid first line (so a lenient parse would load it) before a broken one.
    const SECRET_NQ: &str = "<http://rdfh.ch/users/SECRET> <http://www.w3.org/2000/01/rdf-schema#label> \"secret\" <http://www.knora.org/data/admin> .\nthis is not N-Quads\n";

    #[test]
    fn load_never_reads_admin_or_permission_graphs() {
        let dir = TempDir::new();
        let rdf = dir.path().join("data").join("rdf");
        std::fs::create_dir_all(&rdf).unwrap();
        std::fs::write(rdf.join("data.nq"), DATA_NQ).unwrap();
        std::fs::write(rdf.join("ontology-1.nq"), ONTO_NQ).unwrap();
        std::fs::write(rdf.join("admin.nq"), SECRET_NQ).unwrap();
        std::fs::write(rdf.join("permission.nq"), SECRET_NQ).unwrap();

        let dump = Dump::load(dir.path()).unwrap();

        assert_eq!(dump.store.len().unwrap(), 1, "the ontology quad");
        assert_eq!(dump.data.entries().count(), 1, "the data quad's subject");
        let secret = nn("http://rdfh.ch/users/SECRET");
        assert!(
            dump.store
                .quads_for_pattern(Some(secret.as_ref().into()), None, None, None)
                .next()
                .is_none()
        );
        assert!(dump.data.get(secret.as_str()).is_none());
        assert_eq!(dump.data_graph.as_str(), "http://www.knora.org/data/0803/incunabula");
    }

    #[test]
    fn data_graph_literals_are_read_in_canonical_form() {
        let dir = TempDir::new();
        let rdf = dir.path().join("data").join("rdf");
        std::fs::create_dir_all(&rdf).unwrap();
        let g = "<http://www.knora.org/data/0803/incunabula>";
        let xsd = "http://www.w3.org/2001/XMLSchema#";
        let lines = [
            format!("<http://rdfh.ch/0803/A> <urn:p:dec> \"1.50\"^^<{xsd}decimal> {g} ."),
            format!("<http://rdfh.ch/0803/A> <urn:p:int> \"05\"^^<{xsd}int> {g} ."),
            format!("<http://rdfh.ch/0803/A> <urn:p:bool> \"1\"^^<{xsd}boolean> {g} ."),
            format!("<http://rdfh.ch/0803/A> <urn:p:bad> \"x\"^^<{xsd}integer> {g} ."),
            format!("<http://rdfh.ch/0803/A> <urn:p:str> \"2.0\" {g} ."),
        ];
        std::fs::write(rdf.join("data.nq"), lines.join("\n")).unwrap();
        std::fs::write(rdf.join("ontology-1.nq"), ONTO_NQ).unwrap();

        let dump = Dump::load(dir.path()).unwrap();

        let entry = dump.data.get("http://rdfh.ch/0803/A").unwrap();
        let objects: Vec<(&str, String)> = entry.triples.iter().map(|(p, o)| (p.as_str(), o.to_string())).collect();
        assert_eq!(
            objects,
            vec![
                ("urn:p:bad", format!("\"x\"^^<{xsd}integer>")),
                ("urn:p:bool", format!("\"true\"^^<{xsd}boolean>")),
                ("urn:p:dec", format!("\"1.5\"^^<{xsd}decimal>")),
                ("urn:p:int", format!("\"5\"^^<{xsd}integer>")),
                ("urn:p:str", "\"2.0\"".to_string()),
            ]
        );
    }

    #[test]
    fn a_syntax_error_names_its_line_but_quotes_no_content() {
        let dir = TempDir::new();
        let rdf = dir.path().join("data").join("rdf");
        std::fs::create_dir_all(&rdf).unwrap();
        let broken = format!("{DATA_NQ}<http://rdfh.ch/0803/B> \"SECRET-LITERAL\" broken .\n");
        std::fs::write(rdf.join("data.nq"), broken).unwrap();

        let msg = Dump::load(dir.path()).err().expect("a broken line must fail").to_string();

        assert!(msg.contains("syntax error at line 2"), "{msg}");
        assert!(!msg.contains("SECRET"), "{msg}");
    }

    #[test]
    fn from_store_rejects_two_data_graphs_naming_both() {
        let store = Store::new().unwrap();
        // ZEBRA inserted before APPLE: the message must list them sorted.
        for g in [
            "http://www.knora.org/data/0803/ZEBRA",
            "http://www.knora.org/data/0803/APPLE",
            "http://www.knora.org/ontology/0803/incunabula",
        ] {
            let q = Quad::new(
                nn("http://rdfh.ch/0803/A"),
                nn(crate::model::RDFS_LABEL),
                Literal::new_simple_literal("a"),
                GraphName::NamedNode(nn(g)),
            );
            store.insert(q.as_ref()).unwrap();
        }

        let err = Dump::from_store(store).err().expect("two data graphs must fail");

        let msg = err.to_string();
        let apple = msg.find("0803/APPLE").expect("names APPLE");
        let zebra = msg.find("0803/ZEBRA").expect("names ZEBRA");
        assert!(apple < zebra, "graphs not sorted: {msg}");
    }
}
