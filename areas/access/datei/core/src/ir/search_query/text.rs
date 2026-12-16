//! IR text as the search strings read it, for entity labels (`sets`) and
//! snippets (`snippets`): what an element is under the search profile and
//! the realisation declaration, and text with its whitespace collapsed.

use std::collections::HashSet;

use crate::config::realisation::{PlaceKind, Realisation, XmlName};
use crate::ir::search_profile::{select_rule, ChildRole, InnerWhitespace, Role, RuleKind, SearchProfile};
use crate::ir::search_strings::Target;
use crate::processing::realisation::{self, AnalysedRealisation, Declaration};

/// The profile and the declaration the search strings are read under.
pub struct TextRules {
    profile: SearchProfile,
    declaration: Declaration,
    /// The elements that host a place of the declaration.
    hosts: HashSet<String>,
}

impl TextRules {
    /// `declared` is the declaration the search index is built from.
    pub fn new(profile: SearchProfile, declared: &[Realisation]) -> Self {
        let declaration = realisation::analyse(declared);
        let hosts = declaration
            .realisations
            .iter()
            .flat_map(|r| r.places())
            .map(|p| p.element().as_str().to_string())
            .collect();
        Self { profile, declaration, hosts }
    }

    pub fn profile(&self) -> &SearchProfile {
        &self.profile
    }

    /// Whether the declaration places element `name`; only then does
    /// [`Self::role`] need the names of its children.
    pub fn hosts(&self, name: &str) -> bool {
        self.hosts.contains(name)
    }

    /// The names of the elements the declaration places, for which [`Self::role`] needs the names
    /// of the children.
    pub fn hosts_names(&self) -> impl Iterator<Item = &str> {
        self.hosts.iter().map(String::as_str)
    }

    /// What element `name` is below a parent that is `parent`: below an
    /// element that hosts a pair place, one of its forms or another child;
    /// else, under the profile's rule selected by the element's attributes
    /// (`attr`) and whether an element of a name is open above it (`open`),
    /// an element left out by its parent's rule or an element with its
    /// declared place. `children` names the element children of the
    /// element, when [`Self::hosts`] says it hosts a place.
    pub fn role<'p, 'v>(
        &'p self,
        name: &str,
        parent: Option<NodeRole<'p>>,
        children: &[&str],
        attr: impl Fn(&str) -> Option<&'v str>,
        open: impl Fn(&str) -> bool,
    ) -> NodeRole<'p> {
        if let Some(NodeRole::Ruled { host: Host::Pair { forms, realisation, found, others }, .. }) = parent {
            let form = forms.iter().any(|f| f.as_str() == name).then(|| {
                let finds = realisation.finds(name);
                let target = match (finds, others > 0) {
                    (true, false) => Target::Both,
                    (true, true) => Target::SourceOnly,
                    (false, _) => Target::NormalizedOnly,
                };
                FormRole { target, point: (if finds { found } else { others }) > 1 }
            });
            return NodeRole::Child { form };
        }
        let rule = select_rule(self.profile.rule.iter().filter(|r| r.element == name), attr, open);
        let omitted = matches!(
            parent,
            Some(NodeRole::Ruled { omit, .. }) if omit.iter().any(|c| c.element == name && c.role == Role::Omit)
        );
        NodeRole::Ruled {
            kind: if omitted {
                RuleKind::Omit
            } else {
                rule.map_or(RuleKind::Join, |r| r.kind)
            },
            formatting: rule.is_some_and(|r| r.inner_whitespace == Some(InnerWhitespace::Formatting)),
            omit: rule.map_or(&[][..], |r| r.children.as_slice()),
            host: self.host(name, children),
        }
    }

    fn host<'p>(&'p self, name: &str, children: &[&str]) -> Host<'p> {
        if !self.hosts(name) {
            return Host::Plain;
        }
        for m in realisation::places_of(&self.declaration, name, children, None) {
            let Some(r) = self.declaration.get(m.realisation) else {
                continue;
            };
            match m.place.kind() {
                PlaceKind::Pair { forms } => {
                    let present = children.iter().filter(|c| forms.iter().any(|f| f.as_str() == **c));
                    let (found, others) = present.fold((0, 0), |(found, others), c| {
                        if r.finds(c) {
                            (found + 1, others)
                        } else {
                            (found, others + 1)
                        }
                    });
                    return Host::Pair { forms, realisation: r, found, others };
                }
                PlaceKind::Optional => return Host::Optional { found: r.finds(name) },
                PlaceKind::Value { .. } => {}
            }
        }
        Host::Plain
    }
}

/// What an element is to the search strings.
#[derive(Debug, Clone, Copy)]
pub enum NodeRole<'p> {
    /// A child of an element that hosts a pair place: it takes no rule of
    /// its own.
    Child {
        /// One of the place's forms; `None` for any other child.
        form: Option<FormRole>,
    },
    /// An element under its rule; `join` without one.
    Ruled {
        kind: RuleKind,
        /// Whitespace inside it is formatting.
        formatting: bool,
        /// The rule's children left out.
        omit: &'p [ChildRole],
        /// Its declared place.
        host: Host<'p>,
    },
}

/// How a form of a pair place is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormRole {
    /// The sequences it enters.
    pub target: Target,
    /// It is one reading among several that enter the same sequence.
    pub point: bool,
}

/// The place an element hosts, first pair, else optional.
#[derive(Debug, Clone, Copy)]
pub enum Host<'p> {
    Plain,
    Pair {
        forms: &'p [XmlName],
        realisation: &'p AnalysedRealisation,
        /// How many of the forms diplomatic search finds the element has.
        found: usize,
        /// How many of the others.
        others: usize,
    },
    /// The element's content is present or absent; `found` says whether
    /// diplomatic search finds it.
    Optional {
        found: bool,
    },
}

impl NodeRole<'_> {
    /// An element read as it is: `join`, no formatting.
    pub const PLAIN: NodeRole<'static> = NodeRole::Ruled {
        kind: RuleKind::Join,
        formatting: false,
        omit: &[],
        host: Host::Plain,
    };

    /// Whitespace inside the element is formatting.
    pub fn formatting(self) -> bool {
        matches!(self, NodeRole::Ruled { formatting: true, .. })
    }

    /// The element's rule kind; `None` for a child of a pair place's element.
    pub fn kind(self) -> Option<RuleKind> {
        match self {
            NodeRole::Child { .. } => None,
            NodeRole::Ruled { kind, .. } => Some(kind),
        }
    }

    /// The element hosts a pair place: its own text is skipped.
    pub fn hosts_pair(self) -> bool {
        matches!(self, NodeRole::Ruled { host: Host::Pair { .. }, .. })
    }
}
