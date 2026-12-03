//! IR text as the search strings read it, for entity labels (`sets`) and
//! snippets (`snippets`): what an element is under the search profile, and
//! text with its whitespace collapsed.

use crate::ir::search_profile::{select_rule, ChildRole, InnerWhitespace, Role, RuleKind, SearchProfile};

/// What an element is to the search strings.
#[derive(Debug, Clone, Copy)]
pub enum NodeRole<'p> {
    /// A child of a `variants` element, which takes no rule of its own: a
    /// reading, or a child the rule's child roles leave out.
    Variant { reading: bool },
    /// An element under its rule; `join` without one.
    Ruled {
        kind: RuleKind,
        /// Whitespace inside it is formatting.
        formatting: bool,
        /// A `variants` rule's child roles.
        children: &'p [ChildRole],
    },
}

impl NodeRole<'_> {
    /// An element read as it is: `join`, no formatting.
    pub const PLAIN: NodeRole<'static> = NodeRole::Ruled { kind: RuleKind::Join, formatting: false, children: &[] };

    /// Whitespace inside the element is formatting.
    pub fn formatting(self) -> bool {
        matches!(self, NodeRole::Ruled { formatting: true, .. })
    }

    /// The element's rule kind; `None` for a child of a `variants` element.
    pub fn kind(self) -> Option<RuleKind> {
        match self {
            NodeRole::Variant { .. } => None,
            NodeRole::Ruled { kind, .. } => Some(kind),
        }
    }
}

/// What element `name` is below a parent that is `parent`: under a
/// `variants` element, a reading unless the rule's child roles say
/// otherwise; else the profile's rule selected by the element's attributes
/// (`attr`) and whether an element of a name is open above it (`open`).
pub fn role<'p, 'v>(
    profile: &'p SearchProfile,
    name: &str,
    parent: Option<NodeRole<'p>>,
    attr: impl Fn(&str) -> Option<&'v str>,
    open: impl Fn(&str) -> bool,
) -> NodeRole<'p> {
    if let Some(NodeRole::Ruled { kind: RuleKind::Variants, children, .. }) = parent {
        let reading = children
            .iter()
            .find(|c| c.element == name)
            .is_none_or(|c| c.role == Role::Reading);
        return NodeRole::Variant { reading };
    }
    let rule = select_rule(profile.rule.iter().filter(|r| r.element == name), attr, open);
    NodeRole::Ruled {
        kind: rule.map_or(RuleKind::Join, |r| r.kind),
        formatting: rule.is_some_and(|r| r.inner_whitespace == Some(InnerWhitespace::Formatting)),
        children: rule.map_or(&[][..], |r| r.children.as_slice()),
    }
}
