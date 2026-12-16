//! IR text as the search strings read it, for entity labels (`sets`) and
//! snippets (`snippets`): what an element is under the search profile and
//! the realisation declaration, and text with its whitespace collapsed.

use crate::config::realisation::Realisation;
use crate::ir::search_profile::{select_rule, ChildRole, InnerWhitespace, Role, RuleKind, SearchProfile};
use crate::ir::search_strings::Target;
use crate::processing::realisation::{self, Declaration};
pub use crate::processing::realisation::{Host, ValueHost};

/// The profile and the declaration the search strings are read under.
pub struct TextRules {
    profile: SearchProfile,
    declaration: Declaration,
    /// The names of `hosts` as a JSON array, ascending.
    hosts_json: String,
}

impl TextRules {
    /// `declared` is the declaration the search index is built from.
    pub fn new(profile: SearchProfile, declared: &[Realisation]) -> Self {
        let declaration = realisation::analyse(declared);
        let mut names: Vec<&str> = declaration.elements().hosts.iter().map(String::as_str).collect();
        names.sort_unstable();
        let hosts_json = serde_json::to_string(&names).expect("names serialize");
        Self { profile, declaration, hosts_json }
    }

    pub fn profile(&self) -> &SearchProfile {
        &self.profile
    }

    /// Whether the declaration places element `name`; only then does
    /// [`Self::role`] need the names of its children.
    pub fn hosts(&self, name: &str) -> bool {
        self.declaration.elements().hosts.contains(name)
    }

    /// The names of the elements the declaration places, for which [`Self::role`] needs the names
    /// of the children, as a JSON array.
    pub fn hosts_json(&self) -> &str {
        &self.hosts_json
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
                let target = realisation::form_target(finds, others > 0);
                FormRole { target, point: (if finds { found } else { others }) > 1 }
            });
            return NodeRole::Child { form };
        }
        let route = realisation::route_of(&self.declaration, name, children, None, |a| attr(a).is_some());
        let rule = select_rule(self.profile.rule.iter().filter(|r| r.element == name), &attr, open);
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
            host: route.host,
            value: route.value,
        }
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
        /// Its value place, when it carries the attribute.
        value: Option<ValueHost<'p>>,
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

impl NodeRole<'_> {
    /// An element read as it is: `join`, no formatting.
    pub const PLAIN: NodeRole<'static> = NodeRole::Ruled {
        kind: RuleKind::Join,
        formatting: false,
        omit: &[],
        host: Host::Plain,
        value: None,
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
