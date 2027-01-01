use std::collections::{BTreeMap, BTreeSet};

use oxigraph::io::{RdfFormat, RdfParser};
use oxigraph::model::{Literal, NamedOrBlankNode, Quad, Term};

pub const DATA: &str = include_str!("../testdata/pinned/left-out/dump/data/rdf/data.nq");
pub const ONTOLOGY: &str = include_str!("../testdata/pinned/left-out/dump/data/rdf/ontology-0.nq");

pub const DEPENDENT_LABEL: &str = "LEFT-OUT";

const KB: &str = "http://www.knora.org/ontology/knora-base#";
const IS_PART_OF: &str = "https://ontology.dasch.swiss/dao#isPartOf";
const HAS_TARGET: &str = "http://www.w3.org/ns/oa#hasTarget";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";

pub struct LeftOut {
    pub subjects: BTreeSet<String>,
    pub classes: BTreeSet<String>,
    pub traces: BTreeSet<String>,
    pub resources: usize,
    pub values: usize,
}

pub fn left_out() -> LeftOut {
    let mut subjects: BTreeMap<String, Vec<Quad>> = BTreeMap::new();
    for quad in RdfParser::from_format(RdfFormat::NQuads).for_slice(DATA.as_bytes()) {
        let quad = quad.expect("the fixture parses");
        let NamedOrBlankNode::NamedNode(subject) = &quad.subject else {
            panic!("the fixture has no blank nodes");
        };
        subjects.entry(subject.as_str().to_owned()).or_default().push(quad);
    }

    let mut left_out: BTreeSet<String> = subjects
        .iter()
        .filter(|(_, quads)| is_hidden(quads))
        .map(|(iri, _)| iri.clone())
        .collect();
    loop {
        let below = subjects
            .keys()
            .filter(|iri| left_out.iter().any(|out| iri.starts_with(&format!("{out}/"))));
        let versions = left_out.iter().flat_map(|out| objects(&subjects[out], "previousValue"));
        let more: Vec<String> = below.cloned().chain(versions).filter(|iri| !left_out.contains(iri)).collect();
        if more.is_empty() {
            break;
        }
        left_out.extend(more);
    }

    let is_published =
        |iri: &String, quads: &[Quad]| !left_out.contains(iri) && !objects(quads, "isDeleted").contains(&"true".into());
    let published: BTreeSet<String> = subjects
        .iter()
        .filter(|(iri, quads)| is_published(iri, quads))
        .flat_map(|(_, quads)| terms(quads))
        .collect();
    let mut traces = BTreeSet::new();
    for iri in &left_out {
        let quads = &subjects[iri];
        traces.extend(terms(quads).filter(|term| !published.contains(term)));
        traces.extend(names(iri, quads));
    }
    let links = |iris: &mut dyn Iterator<Item = &String>| -> BTreeSet<(String, String, String)> {
        iris.filter_map(|iri| link(&subjects[iri])).collect()
    };
    let published_links = links(
        &mut subjects
            .iter()
            .filter(|(iri, quads)| is_published(iri, quads))
            .map(|(iri, _)| iri),
    );
    let is_shown = |s: &str, o: &str| published_links.iter().any(|(ps, _, po)| ps == s && po == o);
    for (s, p, o) in links(&mut left_out.iter()) {
        if !is_shown(&s, &o) {
            traces.extend([p.as_str(), IS_PART_OF, HAS_TARGET].map(|p| format!("<{s}> <{p}> <{o}>")));
        }
    }
    let classes = left_out.iter().flat_map(|iri| objects(&subjects[iri], RDF_TYPE)).collect();
    let superseded: BTreeSet<String> = subjects.values().flat_map(|quads| objects(quads, "previousValue")).collect();
    let resource_of = |iri: &str| iri.split_once("/values/").map(|(resource, _)| resource.to_owned());
    let resources = left_out.iter().filter(|iri| resource_of(iri).is_none()).count();
    let values = left_out
        .iter()
        .filter(|iri| resource_of(iri).is_some_and(|resource| !left_out.contains(&resource)))
        .filter(|iri| !superseded.contains(*iri))
        .count();
    LeftOut { subjects: left_out, classes, traces, resources, values }
}

fn is_hidden(quads: &[Quad]) -> bool {
    if objects(quads, LABEL).iter().any(|label| label.starts_with(DEPENDENT_LABEL)) {
        return true;
    }
    let still_image = objects(quads, RDF_TYPE).contains(&format!("{KB}StillImageFileValue"));
    objects(quads, "hasPermissions").iter().any(|permissions| {
        !permissions
            .split('|')
            .any(|entry| entry.contains("knora-admin:UnknownUser") && (still_image || !entry.starts_with("RV ")))
    })
}

fn link(quads: &[Quad]) -> Option<(String, String, String)> {
    let part = |p: &str| objects(quads, &format!("{RDF}{p}")).pop();
    Some((part("subject")?, part("predicate")?, part("object")?))
}

fn names(iri: &str, quads: &[Quad]) -> Vec<String> {
    let mut names = vec![iri.to_owned(), iri.rsplit('/').next().unwrap_or(iri).to_owned()];
    names.extend(objects(quads, "valueHasUUID"));
    for name in objects(quads, "internalFilename") {
        names.extend(name.rsplit_once('.').map(|(stem, _)| format!("{stem}.")));
        names.push(name);
    }
    let in_arks: Vec<String> = names.iter().map(|name| name.replace('-', "=")).collect();
    names.extend(in_arks);
    names
}

fn terms(quads: &[Quad]) -> impl Iterator<Item = String> + '_ {
    quads.iter().flat_map(|quad| {
        let subject = quad.subject.to_string();
        [
            subject.trim_matches(['<', '>']).to_owned(),
            quad.predicate.as_str().to_owned(),
            written(&quad.object),
        ]
    })
}

fn written(term: &Term) -> String {
    match term {
        Term::NamedNode(node) => node.as_str().to_owned(),
        Term::Literal(literal) => {
            let quoted = Literal::new_simple_literal(literal.value()).to_string();
            quoted[1..quoted.len() - 1].to_owned()
        }
        Term::BlankNode(_) => panic!("the fixture has no blank nodes"),
    }
}

fn objects(quads: &[Quad], predicate: &str) -> Vec<String> {
    let full = format!("{KB}{predicate}");
    quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == predicate || quad.predicate.as_str() == full)
        .map(|quad| written(&quad.object))
        .collect()
}
