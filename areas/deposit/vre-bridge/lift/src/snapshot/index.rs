//! The data graph as a sorted per-subject index, filled while the dump loads, and
//! the ontology facts the rules need, read once from the dump's store. Every later
//! step reads these, never the store, so no output or "first X" choice depends on
//! Oxigraph's iteration order.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::sync::Arc;

use oxigraph::model::{GraphNameRef, Literal, NamedNode, NamedNodeRef, NamedOrBlankNode, Term};

use super::violations::{Rule, Violations};
use crate::dump::Dump;
use crate::model::{self, kb, nn};

/// An IRI of the index, its text shared: a subject's with its key in the index, a
/// predicate's with every triple that uses it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Iri(Arc<str>);

impl Iri {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn as_ref(&self) -> NamedNodeRef<'_> {
        // The text was a parsed `NamedNode`'s.
        NamedNodeRef::new_unchecked(&self.0)
    }
}

/// One data-graph subject and its `(predicate, object)` pairs, sorted.
#[cfg_attr(test, derive(Clone))]
pub(crate) struct Entry {
    pub(crate) node: Iri,
    pub(crate) triples: Vec<(Iri, Term)>,
}

/// The data graph keyed by subject IRI. Blank nodes are left out and kept as
/// findings, which [`Index::report_blank_nodes`] records as violations (§1).
#[cfg_attr(test, derive(Clone))]
pub(crate) struct Index {
    subjects: BTreeMap<Arc<str>, Entry>,
    /// Each distinct predicate once, shared by every triple that has it: a dump
    /// has few distinct predicates and uses each on very many triples.
    predicates: HashSet<Arc<str>>,
    /// `(subject, predicate)` of each quad left out for a blank node.
    blank_nodes: BTreeSet<(String, String)>,
}

impl Index {
    /// An empty index for [`Index::add`]; [`Index::finish`] makes it ready to read.
    pub(crate) fn builder() -> Index {
        Index {
            subjects: BTreeMap::new(),
            predicates: HashSet::new(),
            blank_nodes: BTreeSet::new(),
        }
    }

    pub(crate) fn add(&mut self, subject: NamedOrBlankNode, predicate: NamedNode, object: Term) {
        let subject = match subject {
            NamedOrBlankNode::NamedNode(n) => n,
            // Loading renames blank nodes at random, so a blank node's id is never
            // written into the report: that would make it differ from run to run.
            NamedOrBlankNode::BlankNode(_) => {
                self.blank_nodes.insert(("_:".to_owned(), predicate.into_string()));
                return;
            }
        };
        if let Term::BlankNode(_) = &object {
            self.blank_nodes.insert((subject.into_string(), predicate.into_string()));
            return;
        }
        let object = canonical(object);
        let predicate = self.predicate(predicate);
        match self.subjects.get_mut(subject.as_str()) {
            Some(entry) => entry.triples.push((predicate, object)),
            None => {
                let node: Arc<str> = subject.into_string().into();
                let entry = Entry { node: Iri(node.clone()), triples: vec![(predicate, object)] };
                self.subjects.insert(node, entry);
            }
        }
    }

    fn predicate(&mut self, predicate: NamedNode) -> Iri {
        if let Some(shared) = self.predicates.get(predicate.as_str()) {
            return Iri(shared.clone());
        }
        let shared: Arc<str> = predicate.into_string().into();
        self.predicates.insert(shared.clone());
        Iri(shared)
    }

    /// Sorts each subject's pairs and drops repeated ones, as a store holds a quad once.
    pub(crate) fn finish(mut self) -> Index {
        for entry in self.subjects.values_mut() {
            entry.triples.sort_by_cached_key(|(p, o)| (p.clone(), o.to_string()));
            entry.triples.dedup();
            entry.triples.shrink_to_fit();
        }
        self
    }

    pub(crate) fn report_blank_nodes(&self, violations: &mut Violations) {
        for (subject, predicate) in &self.blank_nodes {
            violations.record(Rule::BlankNode, subject, predicate);
        }
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.subjects.values()
    }

    pub(crate) fn get(&self, iri: &str) -> Option<&Entry> {
        self.subjects.get(iri)
    }
}

/// A literal as Oxigraph's store would hold it: one of the XSD datatypes below with a
/// valid lexical, in its canonical form (§1), an integer subtype as `xsd:integer`;
/// anything else as it is. The list is the store's (`oxigraph` 0.5,
/// `storage/numeric_encoder.rs`).
fn canonical(term: Term) -> Term {
    use oxsdatatypes::{
        Boolean, Date, DateTime, DayTimeDuration, Decimal, Double, Duration, Float, GDay, GMonth, GMonthDay, GYear,
        GYearMonth, Integer, Time, YearMonthDuration,
    };
    fn to<T: std::str::FromStr>(lexical: &str) -> Option<Literal>
    where
        Literal: From<T>,
    {
        lexical.parse::<T>().ok().map(Literal::from)
    }
    let Term::Literal(literal) = &term else {
        return term;
    };
    let lexical = literal.value();
    let canonical = match literal.datatype().as_str() {
        "http://www.w3.org/2001/XMLSchema#boolean" => to::<Boolean>(lexical),
        "http://www.w3.org/2001/XMLSchema#float" => to::<Float>(lexical),
        "http://www.w3.org/2001/XMLSchema#double" => to::<Double>(lexical),
        "http://www.w3.org/2001/XMLSchema#integer"
        | "http://www.w3.org/2001/XMLSchema#byte"
        | "http://www.w3.org/2001/XMLSchema#short"
        | "http://www.w3.org/2001/XMLSchema#int"
        | "http://www.w3.org/2001/XMLSchema#long"
        | "http://www.w3.org/2001/XMLSchema#unsignedByte"
        | "http://www.w3.org/2001/XMLSchema#unsignedShort"
        | "http://www.w3.org/2001/XMLSchema#unsignedInt"
        | "http://www.w3.org/2001/XMLSchema#unsignedLong"
        | "http://www.w3.org/2001/XMLSchema#positiveInteger"
        | "http://www.w3.org/2001/XMLSchema#negativeInteger"
        | "http://www.w3.org/2001/XMLSchema#nonPositiveInteger"
        | "http://www.w3.org/2001/XMLSchema#nonNegativeInteger" => to::<Integer>(lexical),
        "http://www.w3.org/2001/XMLSchema#decimal" => to::<Decimal>(lexical),
        "http://www.w3.org/2001/XMLSchema#dateTime" | "http://www.w3.org/2001/XMLSchema#dateTimeStamp" => {
            to::<DateTime>(lexical)
        }
        "http://www.w3.org/2001/XMLSchema#time" => to::<Time>(lexical),
        "http://www.w3.org/2001/XMLSchema#date" => to::<Date>(lexical),
        "http://www.w3.org/2001/XMLSchema#gYearMonth" => to::<GYearMonth>(lexical),
        "http://www.w3.org/2001/XMLSchema#gYear" => to::<GYear>(lexical),
        "http://www.w3.org/2001/XMLSchema#gMonthDay" => to::<GMonthDay>(lexical),
        "http://www.w3.org/2001/XMLSchema#gDay" => to::<GDay>(lexical),
        "http://www.w3.org/2001/XMLSchema#gMonth" => to::<GMonth>(lexical),
        "http://www.w3.org/2001/XMLSchema#duration" => to::<Duration>(lexical),
        "http://www.w3.org/2001/XMLSchema#yearMonthDuration" => to::<YearMonthDuration>(lexical),
        "http://www.w3.org/2001/XMLSchema#dayTimeDuration" => to::<DayTimeDuration>(lexical),
        _ => None,
    };
    canonical.map_or(term, Term::from)
}

/// A reflexive `*` closure (§6, §10) over one ontology relation, computed once for a
/// fixed set of knora-base seeds: every IRI that reaches a seed, the seed included.
pub(crate) struct Closure(BTreeMap<&'static str, BTreeSet<String>>);

impl Closure {
    fn build(dump: &Dump, relation: &str, seeds: &[&'static str]) -> Result<Closure, Box<dyn Error>> {
        let relation = nn(relation);
        let mut children: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for graph in &dump.ontology_graphs {
            let graph = GraphNameRef::NamedNode(graph.as_ref());
            for quad in dump.store.quads_for_pattern(None, Some(relation.as_ref()), None, Some(graph)) {
                let quad = quad?;
                // Only IRI edges: the ontology graphs also hold blank-node restrictions.
                if let (NamedOrBlankNode::NamedNode(child), Term::NamedNode(parent)) = (&quad.subject, &quad.object) {
                    children
                        .entry(parent.as_str().to_string())
                        .or_default()
                        .insert(child.as_str().to_string());
                }
            }
        }
        Ok(Closure(seeds.iter().map(|&seed| (seed, reachers(&children, seed))).collect()))
    }

    /// Whether `iri` reaches `seed`. `seed` must be one the closure was built for:
    /// any other reaches nothing, and the tests' debug build fails on it.
    pub(crate) fn reaches(&self, iri: &str, seed: &str) -> bool {
        debug_assert!(
            self.0.contains_key(seed),
            "closure queried for a seed it was not built with: {seed}"
        );
        self.0.get(seed).is_some_and(|members| members.contains(iri))
    }
}

/// `seed` and every IRI that reaches it through `children`.
fn reachers(children: &BTreeMap<String, BTreeSet<String>>, seed: &str) -> BTreeSet<String> {
    // The visited set is what makes cycles and diamonds terminate.
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut todo = vec![seed.to_string()];
    while let Some(iri) = todo.pop() {
        if visited.insert(iri.clone()) {
            todo.extend(children.get(&iri).into_iter().flatten().cloned());
        }
    }
    visited
}

/// Class seeds of `rdfs:subClassOf*`: the knora-base classes a project resource may use directly.
const CLASS_SEEDS: &[&str] = &[kb::REGION, kb::LINK_OBJ];
/// Property seeds of `rdfs:subPropertyOf*`: the §6 rules decided by predicate
/// alone, and §10's target properties and comment property.
const PROPERTY_SEEDS: &[&str] = &[
    kb::IS_PART_OF,
    kb::SEQNUM,
    kb::HAS_STANDOFF_LINK_TO,
    kb::IS_REGION_OF,
    kb::HAS_LINK_TO,
    kb::HAS_COMMENT,
];

/// What the project ontology graphs contribute: the declared classes, the term
/// namespaces and the two closures (§6). Both also drive §10: the class closure
/// decides which resources are annotations, the property closure their motivation
/// and targets. Nothing from them is emitted (§11).
pub(crate) struct Ontology {
    classes: BTreeSet<String>,
    namespaces: Vec<String>,
    pub(crate) sub_class: Closure,
    pub(crate) sub_property: Closure,
}

impl Ontology {
    pub(crate) fn build(dump: &Dump) -> Result<Ontology, Box<dyn Error>> {
        let mut classes = BTreeSet::new();
        for graph in &dump.ontology_graphs {
            let graph = GraphNameRef::NamedNode(graph.as_ref());
            let pattern = dump.store.quads_for_pattern(
                None,
                Some(nn(model::RDF_TYPE).as_ref()),
                Some(nn(model::OWL_CLASS).as_ref().into()),
                Some(graph),
            );
            for quad in pattern {
                if let NamedOrBlankNode::NamedNode(class) = quad?.subject {
                    classes.insert(class.as_str().to_string());
                }
            }
        }
        Ok(Ontology {
            classes,
            namespaces: dump.ontology_graphs.iter().map(|g| format!("{}#", g.as_str())).collect(),
            sub_class: Closure::build(dump, model::RDFS_SUBCLASSOF, CLASS_SEEDS)?,
            sub_property: Closure::build(dump, model::RDFS_SUBPROPERTYOF, PROPERTY_SEEDS)?,
        })
    }

    /// §2: a class declared in a project ontology, or `kb:Region`/`kb:LinkObj`
    /// or anything reaching them by `rdfs:subClassOf*`.
    pub(crate) fn is_resource_class(&self, class: &str) -> bool {
        self.classes.contains(class) || CLASS_SEEDS.iter().any(|seed| self.sub_class.reaches(class, seed))
    }

    /// Whether `iri` lies in a project ontology's term namespace (§11).
    pub(crate) fn is_project_term(&self, iri: &str) -> bool {
        self.namespaces.iter().any(|ns| iri.starts_with(ns.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use oxigraph::model::Literal;

    use super::*;

    #[test]
    fn every_triple_with_one_predicate_shares_its_text() {
        let mut index = Index::builder();
        for subject in ["http://rdfh.ch/0803/A", "http://rdfh.ch/0803/B"] {
            index.add(
                nn(subject).into(),
                nn(model::RDFS_LABEL),
                Literal::new_simple_literal("a").into(),
            );
        }
        let index = index.finish();

        let predicate = |subject: &str| index.get(subject).map(|e| e.triples[0].0.0.clone());
        let (a, b) = (predicate("http://rdfh.ch/0803/A"), predicate("http://rdfh.ch/0803/B"));
        assert!(matches!((a, b), (Some(a), Some(b)) if Arc::ptr_eq(&a, &b)));
    }
}
