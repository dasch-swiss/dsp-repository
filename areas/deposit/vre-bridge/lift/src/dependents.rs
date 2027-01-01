use std::collections::{BTreeSet, HashMap};

use oxigraph::model::Term;

use crate::model::{self, kb};
use crate::selection::Selection;
use crate::snapshot::index::{Entry, Index, Ontology};
use crate::snapshot::kinds::{self, Kind, Subjects};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Anchor {
    Whole,
    Target,
}

fn anchor(ontology: &Ontology, class: &str, predicate: &str) -> Option<Anchor> {
    let is = |seed| ontology.sub_property.reaches(predicate, seed);
    if is(kb::IS_PART_OF) {
        return Some(Anchor::Whole);
    }
    if is(kb::SEQNUM) || is(kb::HAS_STANDOFF_LINK_TO) {
        return None;
    }
    let targets = [(kb::REGION, kb::IS_REGION_OF), (kb::LINK_OBJ, kb::HAS_LINK_TO)];
    targets
        .iter()
        .any(|(annotation, property)| is(property) && ontology.sub_class.reaches(class, annotation))
        .then_some(Anchor::Target)
}

pub(crate) fn left_out_resources(
    index: &Index,
    subjects: &Subjects,
    ontology: &Ontology,
    selection: &Selection,
    hidden: &BTreeSet<String>,
) -> BTreeSet<String> {
    if hidden.is_empty() {
        return BTreeSet::new();
    }
    let class_of = |iri: &str| subjects.get(iri).and_then(|s| s.class.as_ref()).map(|c| c.as_str());

    let mut described: HashMap<(&str, &str, &str), bool> = HashMap::new();
    for link in selection.values().filter(|v| subjects.kind(v) == Some(Kind::LinkValue)) {
        let Some(entry) = index.get(link) else {
            continue;
        };
        let part = |p| only_iri(entry, p);
        if let (Some(s), Some(p), Some(o)) =
            (part(model::RDF_SUBJECT), part(model::RDF_PREDICATE), part(model::RDF_OBJECT))
        {
            if class_of(s).is_some_and(|class| anchor(ontology, class, p).is_some()) {
                *described.entry((s, p, o)).or_default() |= !hidden.contains(link);
            }
        }
    }

    let mut todo: Vec<&str> = selection.resources().filter(|r| hidden.contains(*r)).collect();
    let mut anchors: HashMap<(&str, Anchor), usize> = HashMap::new();
    let mut hanging_on: HashMap<&str, Vec<(&str, Anchor)>> = HashMap::new();
    let mut lost: Vec<(&str, Anchor)> = Vec::new();
    for resource in selection.resources() {
        let (Some(entry), Some(class)) = (index.get(resource), class_of(resource)) else {
            continue;
        };
        let mut geometries = Vec::new();
        for (p, o) in &entry.triples {
            let Term::NamedNode(o) = o else {
                continue;
            };
            if selection.has_value(o.as_str()) {
                if class_of(o.as_str()) == Some(kb::GEOM_VALUE) {
                    geometries.push(o.as_str());
                }
                continue;
            }
            let Some(&shown) = described.get(&(resource, p.as_str(), o.as_str())) else {
                continue;
            };
            let Some(anchor) = anchor(ontology, class, p.as_str()).filter(|_| selection.has_resource(o.as_str()))
            else {
                continue;
            };
            if shown {
                *anchors.entry((resource, anchor)).or_default() += 1;
                hanging_on.entry(o.as_str()).or_default().push((resource, anchor));
            } else {
                lost.push((resource, anchor));
            }
        }
        let lost_geometry = !geometries.is_empty() && geometries.iter().all(|g| hidden.contains(*g));
        if lost_geometry && ontology.sub_class.reaches(class, kb::REGION) {
            todo.push(resource);
        }
    }
    todo.extend(
        lost.iter()
            .filter(|held| !anchors.contains_key(held))
            .map(|(resource, _)| *resource),
    );

    let mut left_out = BTreeSet::new();
    while let Some(resource) = todo.pop() {
        if !left_out.insert(resource.to_owned()) {
            continue;
        }
        for held in hanging_on.remove(resource).unwrap_or_default() {
            if let Some(remaining) = anchors.get_mut(&held) {
                *remaining -= 1;
                if *remaining == 0 {
                    todo.push(held.0);
                }
            }
        }
    }
    left_out
}

fn only_iri<'e>(entry: &'e Entry, p: &str) -> Option<&'e str> {
    match kinds::objects(entry, p).as_slice() {
        [Term::NamedNode(n)] => Some(n.as_str()),
        _ => None,
    }
}
