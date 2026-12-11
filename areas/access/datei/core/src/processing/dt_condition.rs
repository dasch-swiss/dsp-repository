//! Display conditions for the DaTEI Table pipeline — a **subset of
//! CEL** (Common Expression Language). Stored as raw text, validated at
//! save time, compiled once per render, evaluated per firing.
//!
//! # The subset
//!
//! Boolean ops `&& || !`; comparisons `== != < <= > >=`; string,
//! number (f64), and boolean literals. A node is in play in a row,
//! cell, band cell and reference condition. Bindings: `node.name`,
//! `node.id` (where a node is in play), `chunk.index`, `file.name`.
//! Functions: `attr("name")` (attribute of the matched node, `""`
//! when absent, `xml:id` included; where a node is in play),
//! `milestone("kind", "attr")` (that attribute of the last milestone
//! of that kind before the matched node, `""` when there is none; both
//! arguments quoted; where a node is in play),
//! `param("x")` (request query parameter, `""` when absent),
//! `hasToken(s, t)` (`t` is non-empty and one of the
//! whitespace-separated tokens of `s`), `+` on strings (concatenation;
//! a numeric literal or `num(…)` operand is rejected at save),
//! `hasDescendant(subject, element, attr, value)` and
//! `hasAncestor(…)` (some descendant / ancestor element has that
//! attribute equal to `value`) with the `…Token` forms (the attribute
//! holds `value` as a whitespace-separated token); `subject` is
//! `"node"` or, in a reference condition, `"entry"`, and `subject`,
//! `element` and `attr` are quoted,
//! `entryAttr("name")` (attribute of the entry node, `""` when absent;
//! reference conditions only),
//! `matches(s, re)` — also CEL-native method form `s.matches(re)` —
//! plus `s.startsWith(…)`, `s.endsWith(…)`, `num(s)`, `exists(s)`
//! (non-empty test), and `seg(s, sep, i)` (split-and-index,
//! Python-style negative indices, out-of-range ⇒ `""`).
//!
//! Everything else CEL can parse is **rejected at save**: the reserved
//! growth names (`var`, `key`, `date`, `duration`) with a "not yet
//! available" message, comprehensions/macros, list/map/struct
//! literals, unknown bindings and functions, and operators outside the
//! surface (arithmetic other than string `+`, ternary, `in`, indexing). Enforcement walks
//! the crate's public AST, so it is exact, not textual.
//!
//! # Error policy (Appendix A)
//!
//! Errors never surface to the reader: a condition that fails at
//! render — evaluation error (type mismatch, `num("")`), a non-boolean
//! result, or even a compile failure (reachable via a restored
//! definition that bypassed save validation) — evaluates to **false**,
//! suppressing the firing or cell. Silence over a wrong guess.
//!
//! Evaluation never uses the CEL default environment: every context is
//! built from [`cel::Context::empty`] plus the curated registry above,
//! so the language surface cannot widen by accident.

use std::collections::HashMap;
use std::sync::Arc;

use cel::common::ast::{Expr, IdedExpr};
use cel::extractors::This;
use cel::{Context, ExecutionError, Program, Value};
use regex::Regex;

use crate::ir::image_query::BoundImage;

/// Where a condition sits, which decides its allowed bindings: table
/// conditions have no matched node, so `node.*` and `attr(…)` are
/// rejected there at save time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExprContext {
    Table,
    Row,
    Cell,
    /// A driven band's guard — which alignments the band paints.
    ///
    /// Like [`ExprContext::Table`] it has no single node (a band spans
    /// every column, so `node.*` and `attr(…)` are unbound), but unlike
    /// it the grid bindings *are* available: `alignment.*`, `window.id`
    /// and the `colName(…)` / `colId(…)` functions.
    BandGuard,
    /// A driven band cell's condition — whether this one column paints.
    ///
    /// Has both a node (its own) and the grid bindings, plus `column.*`.
    BandCell,
    /// A reference link's condition — whether the link applies to one
    /// referencing node.
    ///
    /// Has a node (the referencing one) and no grid bindings; `entryAttr(…)`
    /// and the `"entry"` subject of the relation functions are bound.
    Reference,
}

impl ExprContext {
    fn has_node(self) -> bool {
        !matches!(self, ExprContext::Table | ExprContext::BandGuard)
    }

    /// Whether the driven-grid bindings are in scope. Only a file-driven
    /// view binds them; a sequential table has no alignment.
    fn has_grid(self) -> bool {
        matches!(self, ExprContext::BandGuard | ExprContext::BandCell)
    }

    /// How to name this context in a save-time message.
    fn noun(self) -> &'static str {
        match self {
            ExprContext::Table => "a table condition",
            ExprContext::Row => "a row condition",
            ExprContext::Cell => "a cell condition",
            ExprContext::BandGuard => "a band guard",
            ExprContext::BandCell => "a band cell condition",
            ExprContext::Reference => "a reference condition",
        }
    }
}

/// One save-time validation finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtConditionError {
    pub message: String,
}

fn err(message: impl Into<String>) -> DtConditionError {
    DtConditionError { message: message.into() }
}

/// The reserved growth names: rejected with a distinct
/// message so the operator learns they are spelled right but not here
/// yet.
const RESERVED: &[&str] = &["var", "key", "date", "duration"];

/// Callable functions of the v1 surface (besides operators).
const FUNCTIONS: &[&str] = &[
    "attr",
    "milestone",
    "param",
    "matches",
    "startsWith",
    "endsWith",
    "num",
    "exists",
    "seg",
    "colName",
    "colId",
    "hasToken",
    "hasDescendant",
    "hasDescendantToken",
    "hasAncestor",
    "hasAncestorToken",
    "entryAttr",
];

/// The relation functions: `(subject, element, attr, value)`.
const RELATION_FUNCTIONS: &[&str] = &["hasDescendant", "hasDescendantToken", "hasAncestor", "hasAncestorToken"];

/// Operator call names of the v1 surface (CEL parses operators as
/// calls named `_op_`).
const OPERATORS: &[&str] = &[
    "_&&_", "_||_", "!_", "_==_", "_!=_", "_<_", "_<=_", "_>_", "_>=_", "_+_",
];

/// The variable roots of the v1 surface and their allowed fields.
fn allowed_fields(root: &str, ctx: ExprContext) -> Option<&'static [&'static str]> {
    match root {
        "node" if ctx.has_node() => Some(&["name", "id"]),
        "chunk" => Some(&["index"]),
        "file" => Some(&["name"]),
        // The driven-grid roots. `alignment.type` is the primary
        // selector a band guard is written against; it is *unbound*
        // when the driving file declares no type, so a type guard is
        // false rather than matching "" — which is why an untyped file
        // needs a `colName(…)` guard instead.
        //
        // `alignment.kind` answers the other question: `type` is what
        // the generator says an alignment *means*, `kind` is which
        // element *wrote* it. Always bound, because every alignment is
        // one or the other, so it reaches an untyped file that `type`
        // cannot.
        "alignment" if ctx.has_grid() => Some(&["id", "index", "kind", "type"]),
        "window" if ctx.has_grid() => Some(&["id"]),
        // `column.*` names *this* cell's position, so it exists only
        // where there is one column. A band spans every column.
        "column" if matches!(ctx, ExprContext::BandCell) => Some(&["id", "index"]),
        _ => None,
    }
}

/// Validate one condition for its context. Empty findings = valid.
/// Runs: CEL parse (positional messages) → AST subset walk (exact
/// rejection of everything outside the surface, incl. per-field checks
/// on the bindings and pre-compilation of literal `matches` patterns).
pub fn validate(source: &str, ctx: ExprContext) -> Vec<DtConditionError> {
    let program = match Program::compile(source) {
        Ok(p) => p,
        Err(errors) => {
            return errors
                .errors
                .iter()
                .map(|e| err(format!("parse error at {}:{}: {}", e.pos.0, e.pos.1, e.msg)))
                .collect();
        }
    };
    let mut findings = Vec::new();
    walk(program.expression(), ctx, &mut findings);
    // Only when every name resolved: an expression full of unknown
    // bindings is already reported, and adding "this is not a
    // condition" on top of that is noise about a symptom.
    if findings.is_empty() && !yields_boolean(program.expression()) {
        findings.push(err("a condition must be a test, not a value — compare it, as in \
             `colName(\"wD\") != \"\"`"));
    }
    findings
}

/// Functions whose result is a boolean, so they may stand as a whole
/// condition. The rest (`colName`, `colId`, `param`, `attr`, `seg`,
/// `num`) yield a string or a number.
const BOOLEAN_FUNCTIONS: &[&str] = &[
    "matches",
    "startsWith",
    "endsWith",
    "exists",
    "hasToken",
    "hasDescendant",
    "hasDescendantToken",
    "hasAncestor",
    "hasAncestorToken",
];

/// Whether an expression yields a boolean, and so can be a condition on
/// its own.
///
/// A condition is evaluated as `Ok(Value::Bool(true))` — anything else,
/// including a perfectly valid string, is **false**. So
/// `colName("wD")` is not a filter that keeps witness D: it is a guard
/// that never fires, and before this check it saved happily and painted
/// nothing, with nothing anywhere saying why.
fn yields_boolean(expr: &IdedExpr) -> bool {
    match &expr.expr {
        // `true` / `false`. Any other literal (a string, a number) is
        // not a condition.
        Expr::Literal(lit) => matches!(lit, cel::common::ast::LiteralValue::Boolean(_)),
        // An operator application: `a == b`, `a && b`, `!a`.
        Expr::Call(call) => {
            let name = call.func_name.as_str();
            (OPERATORS.contains(&name) && name != "_+_") || BOOLEAN_FUNCTIONS.contains(&name)
        }
        // Everything else — a bare identifier, `node.name`,
        // `colName(…)` — is a value, not a test. `walk` reports the
        // unresolvable ones; this reports the resolvable ones that are
        // simply the wrong shape.
        _ => false,
    }
}

fn walk(expr: &IdedExpr, ctx: ExprContext, findings: &mut Vec<DtConditionError>) {
    match &expr.expr {
        Expr::Literal(_) => {}
        Expr::Ident(name) => {
            // A bare identifier: legal only as a variable root used
            // with a field selection, which `Expr::Select` handles
            // without recursing here — so a bare root at expression
            // level is a misuse ("node" alone is not a boolean).
            if RESERVED.contains(&name.as_str()) {
                findings.push(err(format!("`{name}` is not yet available")));
            } else {
                findings.push(err(format!("unknown binding `{name}`")));
            }
        }
        Expr::Select(sel) => {
            // Only `root.field` on the known roots, with known fields.
            match &sel.operand.expr {
                Expr::Ident(root) => match allowed_fields(root, ctx) {
                    Some(fields) if fields.contains(&sel.field.as_str()) => {}
                    Some(_) => findings.push(err(format!("`{root}` has no binding `.{}`", sel.field))),
                    None if root == "node" => {
                        findings.push(err(format!("`node` bindings are not available in {}", ctx.noun())))
                    }
                    None if root == "column" && ctx.has_grid() => findings
                        .push(err("`column` bindings are not available in a band guard — a band \
                         spans every column")),
                    None if (root == "alignment" || root == "window") && !ctx.has_grid() => {
                        findings.push(err(format!("`{root}` bindings are only available in a file-driven view")))
                    }
                    None if RESERVED.contains(&root.as_str()) => {
                        findings.push(err(format!("`{root}` is not yet available")))
                    }
                    None => findings.push(err(format!("unknown binding `{root}`"))),
                },
                _ => findings.push(err("field selection is only available on the named bindings")),
            }
        }
        Expr::Call(call) => {
            let name = call.func_name.as_str();
            let is_operator = OPERATORS.contains(&name);
            let is_function = FUNCTIONS.contains(&name);
            if !is_operator && !is_function {
                if RESERVED.contains(&name) {
                    findings.push(err(format!("`{name}` is not yet available")));
                } else if name.starts_with('_') && name.ends_with('_') {
                    findings.push(err(format!("operator `{}` is not yet available", name.trim_matches('_'))));
                } else {
                    findings.push(err(format!("unknown function `{name}`")));
                }
            }
            if name == "attr" && !ctx.has_node() {
                findings.push(err(format!("`attr(…)` is not available in {}", ctx.noun())));
            }
            // The kinds a condition looks up are gathered before the
            // render (`milestone_kinds`), so both arguments are fixed.
            if name == "milestone" {
                if !ctx.has_node() {
                    findings.push(err(format!("`milestone(…)` is not available in {}", ctx.noun())));
                }
                if call.target.is_some() || call.args.len() != 2 || !call.args.iter().all(is_string_literal) {
                    findings.push(err("`milestone(…)` takes a milestone kind and an attribute, both \
                         quoted, as in `milestone(\"pb\", \"n\")`"));
                }
            }
            // The relation facts a condition reads are gathered before
            // the render (`relation_calls`), so subject, element and
            // attribute are fixed.
            if RELATION_FUNCTIONS.contains(&name) {
                let shaped =
                    call.target.is_none() && call.args.len() == 4 && call.args[..3].iter().all(is_string_literal);
                if !shaped {
                    findings.push(err(format!(
                        "`{name}(…)` takes a subject, an element and an attribute, all \
                         quoted, and a value, as in `{name}(\"node\", \"note\", \"type\", \
                         \"gloss\")`"
                    )));
                } else if let Some(subject) = string_literal(&call.args[0]) {
                    match RelationSubject::from_literal(subject) {
                        Some(RelationSubject::Node) if !ctx.has_node() => {
                            findings.push(err(format!("`{name}(\"node\", …)` is not available in {}", ctx.noun())))
                        }
                        Some(RelationSubject::Entry) if ctx != ExprContext::Reference => findings.push(err(format!(
                            "`{name}(\"entry\", …)` is only available in a reference \
                                 condition"
                        ))),
                        Some(_) => {}
                        None => findings.push(err(format!(
                            "`{name}(…)` subject must be \"node\" or \"entry\", not \"{subject}\""
                        ))),
                    }
                }
            }
            if name == "hasToken" && (call.target.is_some() || call.args.len() != 2) {
                findings.push(err("`hasToken(…)` takes a string and a token"));
            }
            if name == "entryAttr" {
                if ctx != ExprContext::Reference {
                    findings.push(err(format!("`entryAttr(…)` is not available in {}", ctx.noun())));
                }
                if call.target.is_some() || call.args.len() != 1 || !call.args.iter().all(is_string_literal) {
                    findings.push(err("`entryAttr(…)` takes one quoted attribute name, as in \
                         `entryAttr(\"type\")`"));
                }
            }
            // `+` refuses a numeric literal and `num(…)` as an operand.
            if name == "_+_"
                && call.args.iter().any(|a| match &a.expr {
                    Expr::Literal(
                        cel::common::ast::LiteralValue::Int(_)
                        | cel::common::ast::LiteralValue::UInt(_)
                        | cel::common::ast::LiteralValue::Double(_),
                    ) => true,
                    Expr::Call(inner) => inner.func_name == "num",
                    _ => false,
                })
            {
                findings.push(err("`+` joins strings only — a number cannot be an operand"));
            }
            // `colName(…)` / `colId(…)` ask one column of *this
            // alignment* what it holds, so they exist only in a
            // file-driven view.
            if (name == "colName" || name == "colId") && !ctx.has_grid() {
                findings.push(err(format!("`{name}(…)` is only available in a file-driven view")));
            }
            // Pre-compile literal `matches` patterns — CEL only
            // compiles them at evaluation time, so save-time checking
            // is our job. The pattern is the last argument in both
            // forms (`matches(s, re)` and `s.matches(re)`).
            if name == "matches" {
                if let Some(IdedExpr {
                    expr: Expr::Literal(cel::common::ast::LiteralValue::String(pattern)),
                    ..
                }) = call.args.last()
                {
                    // CelString derefs to `str`.
                    let pattern: &str = pattern;
                    if let Err(e) = Regex::new(pattern) {
                        findings.push(err(format!("invalid pattern: {e}")));
                    }
                }
            }
            if let Some(target) = &call.target {
                walk(target, ctx, findings);
            }
            for arg in &call.args {
                walk(arg, ctx, findings);
            }
        }
        Expr::Comprehension(_) => findings.push(err("comprehensions/macros are not in the condition subset")),
        Expr::List(_) | Expr::Map(_) | Expr::Struct(_) => {
            findings.push(err("list/map literals are not in the condition subset"))
        }
        Expr::Unspecified => findings.push(err("empty expression")),
    }
}

/// A condition compiled once per render. `None` inside means the
/// source failed to compile — evaluation is then `false` (Appendix A:
/// render-time compile failure behaves like any other error).
#[derive(Debug)]
pub struct CompiledCondition {
    program: Option<Program>,
    /// Whether this condition calls one of the [`DYNAMIC_FUNCTIONS`] that
    /// capture per-firing data, and therefore needs its own root
    /// context — see [`eval_in_grid`](CompiledCondition::eval_in_grid).
    ///
    /// Decided once at compile time rather than per firing: it is a
    /// property of the source text, and the whole point is to keep work
    /// out of the evaluation loop.
    uses_dynamic_functions: bool,
}

/// The functions that close over data belonging to one firing. They
/// cannot be registered on a shared context, so a condition using any
/// of them pays for a root of its own.
const DYNAMIC_FUNCTIONS: &[&str] = &[
    "param",
    "attr",
    "milestone",
    "colName",
    "colId",
    "hasDescendant",
    "hasDescendantToken",
    "hasAncestor",
    "hasAncestorToken",
    "entryAttr",
];

fn string_literal(expr: &IdedExpr) -> Option<&str> {
    match &expr.expr {
        Expr::Literal(cel::common::ast::LiteralValue::String(s)) => Some(s),
        _ => None,
    }
}

fn is_string_literal(expr: &IdedExpr) -> bool {
    string_literal(expr).is_some()
}

/// Whose relatives a relation function looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationSubject {
    Node,
    /// The entry node, carried by the `entry` argument of
    /// [`CompiledCondition::eval_with_entry`].
    Entry,
}

impl RelationSubject {
    /// The subject a relation function's first argument names; `None`
    /// for anything but `"node"` and `"entry"`.
    pub fn from_literal(literal: &str) -> Option<Self> {
        match literal {
            "node" => Some(Self::Node),
            "entry" => Some(Self::Entry),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Relation {
    Descendant,
    Ancestor,
}

/// One relation lookup: the `attr` values of the `element`-named
/// descendants or ancestors of a subject. The equals and token forms of
/// a function share one call, because the gathered facts are the
/// attribute values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelationCall {
    pub relation: Relation,
    pub element: String,
    pub attr: String,
}

/// The relation lookups a condition makes, distinct and in source
/// order. Empty for a source that does not compile.
pub fn relation_calls(source: &str) -> Vec<(RelationSubject, RelationCall)> {
    fn collect(expr: &IdedExpr, out: &mut Vec<(RelationSubject, RelationCall)>) {
        if let Expr::Call(call) = &expr.expr {
            let relation = match call.func_name.as_str() {
                "hasDescendant" | "hasDescendantToken" => Some(Relation::Descendant),
                "hasAncestor" | "hasAncestorToken" => Some(Relation::Ancestor),
                _ => None,
            };
            if let (Some(relation), [subject, element, attr, _]) = (relation, call.args.as_slice()) {
                let subject = string_literal(subject).and_then(RelationSubject::from_literal);
                if let (Some(subject), Some(element), Some(attr)) =
                    (subject, string_literal(element), string_literal(attr))
                {
                    let found = (
                        subject,
                        RelationCall {
                            relation,
                            element: element.to_string(),
                            attr: attr.to_string(),
                        },
                    );
                    if !out.contains(&found) {
                        out.push(found);
                    }
                }
            }
            if let Some(target) = &call.target {
                collect(target, out);
            }
            for arg in &call.args {
                collect(arg, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Ok(program) = Program::compile(source) {
        collect(program.expression(), &mut out);
    }
    out
}

/// The milestone kinds a condition looks up: the first argument of each
/// `milestone(…)` call. Empty for a source that does not compile.
pub fn milestone_kinds(source: &str) -> Vec<String> {
    fn collect(expr: &IdedExpr, out: &mut Vec<String>) {
        if let Expr::Call(call) = &expr.expr {
            if call.func_name == "milestone" {
                if let Some(IdedExpr {
                    expr: Expr::Literal(cel::common::ast::LiteralValue::String(kind)),
                    ..
                }) = call.args.first()
                {
                    let kind: &str = kind;
                    out.push(kind.to_string());
                }
            }
            if let Some(target) = &call.target {
                collect(target, out);
            }
            for arg in &call.args {
                collect(arg, out);
            }
        }
    }
    let mut out = Vec::new();
    if source.contains("milestone") {
        if let Ok(program) = Program::compile(source) {
            collect(program.expression(), &mut out);
        }
    }
    out
}

/// Compile for evaluation. Never fails: a bad source yields a
/// condition that evaluates to `false`.
pub fn compile(source: &str) -> CompiledCondition {
    // A substring test on the source, not an AST walk. These names are
    // not user-definable and the language has no string interpolation,
    // so the substring cannot appear in a condition that does not call
    // them — and the direction a false positive errs in is the safe
    // one: an unnecessary root context costs a few registrations, while a
    // missed one would leave the function unresolvable.
    let uses_dynamic_functions = DYNAMIC_FUNCTIONS.iter().any(|f| source.contains(f));
    CompiledCondition {
        program: Program::compile(source).ok(),
        uses_dynamic_functions,
    }
}

/// Per-render evaluation environment (shared by every firing).
#[derive(Debug, Clone)]
pub struct DtConditionEnv {
    /// The current chunk's position in the sequential render. `None` for
    /// a `Table` slot rendered on a unit that is not a chunk — a view
    /// with no chunking, or a driven window — where there is no
    /// sequential-chunk position: then `chunk.index`
    /// is an unbound reference and any condition touching it evaluates
    /// `false` (unknown-reference ⇒ false), rather than reading a
    /// guessed value.
    pub chunk_index: Option<i64>,
    /// The file the current node came from. `None` where there is no
    /// single one — a cell rendered for a unit spanning every file —
    /// and then `file.name` is unbound on the same terms as
    /// `chunk.index` above. Binding it to `""` instead would make
    /// `matches(".*")`, `endsWith("")` and `== ""` true, which is a
    /// guessed answer, not silence.
    pub file_name: Option<String>,
    /// Request query parameters; missing keys read as `""`.
    pub params: Arc<HashMap<String, String>>,
}

/// Per-firing grid position, for a cell painted on a driven grid.
///
/// Separate from [`DtConditionEnv`], which is shared by every firing of
/// one render: these vary per cell. `None` wherever there is no grid —
/// the sequential table's firings — and then `column.*`, `row.*` and
/// `window.id` are unbound references, so a condition naming one is
/// `false` on the same terms as `chunk.index` off a sequential render.
#[derive(Debug, Clone, Default)]
pub struct DtGridBindings {
    /// The declared `@domains` entry this cell paints (without its
    /// `#`) and its position in the window's `@domains` order.
    ///
    /// `None` for a **row**-level condition: a row spans every
    /// column, so there is no one column to name. Then `column.id`
    /// and `column.index` are unbound rather than sentinels — binding
    /// `""` and `-1` would make `column.id == ""`,
    /// `column.id.matches(".*")` and `column.index < 0` all true,
    /// which is a guessed answer where the honest one is silence.
    pub column: Option<(String, i64)>,
    /// The declared `<link xml:id>` of the alignment, and its
    /// position within the window.
    ///
    /// The id is `None` where the painting cell does not know it;
    /// `alignment.index` is always answerable, since a cell always
    /// belongs to a declared alignment.
    pub alignment_id: Option<String>,
    pub alignment_index: i64,
    /// The declared `<linkGrp xml:id>` of the containing window.
    pub window_id: String,
    /// What the driving file declared this alignment to be
    /// (`<link @type>`), or `None` when it declared nothing.
    ///
    /// Unbound when absent, so `alignment.type == "header"` is false
    /// on an untyped file rather than matching an empty string —
    /// the same silence-over-a-guess rule the other optional
    /// bindings keep.
    pub alignment_type: Option<String>,
    /// Which element declared this alignment: `"link"` or `"ptr"`.
    ///
    /// Not optional, unlike [`alignment_type`](Self::alignment_type) —
    /// every alignment was written by one of the two, so a guard on it
    /// is answerable even for a file that declares no types at all.
    /// Empty only on a bindings value built for a context that has no
    /// alignment, where the whole `alignment` root is unreachable.
    pub alignment_kind: String,
    /// Every column of this alignment and the node it holds, for a
    /// band guard to inspect.
    ///
    /// A band spans the whole alignment, so `node.*` has no single
    /// answer and stays unbound. `col("wA").name` asks a column by
    /// id instead — a function rather than a bare variable because a
    /// witness `@xml:id` may contain `-` or `.`, which no identifier
    /// grammar accepts.
    ///
    /// Empty at cell level, where `node.*` already answers.
    pub columns: Vec<(String, Option<DtNodeBindings>)>,
    /// The `alignment` and `window` maps, built on first use and
    /// reused for every later firing against these same bindings.
    ///
    /// Converting a `HashMap` into a bound CEL variable is by far the
    /// most expensive part of setting up an evaluation — measured at
    /// ~55 ms per 100,000 bindings, against ~8 ms to build the map and
    /// ~0.4 ms to open a child scope. Both of these maps are constant
    /// across every band guard and every cell condition of one
    /// alignment, so building them once per alignment instead of once
    /// per firing removes most of that.
    ///
    /// `column` is deliberately *not* cached: it changes per cell,
    /// which is the granularity the cache would be keyed at anyway.
    ///
    /// Not part of the value: two `DtGridBindings` describing the same
    /// alignment are equal whether or not either has been evaluated
    /// yet, and the cache is rebuilt from the fields it caches.
    ///
    /// Public so the construction sites can keep struct-literal syntax
    /// with `..Default::default()`; treat it as private.
    #[doc(hidden)]
    pub cache: std::cell::OnceCell<(Value, Value)>,
}

impl DtGridBindings {
    /// The `alignment` and `window` maps for these bindings.
    ///
    /// # Do not mutate these bindings after evaluating them
    ///
    /// The cache is filled by the first evaluation and never
    /// invalidated, because nothing here can observe a field being
    /// overwritten. Reusing one `DtGridBindings` across alignments —
    /// assigning `alignment_id`, `alignment_index` and the rest in a
    /// loop — therefore evaluates every alignment after the first
    /// against the *first* one's values, silently and with no error.
    ///
    /// Construct a fresh one per alignment instead. That is what the
    /// cache makes cheap: the expensive part was never building the
    /// struct, it was converting its maps into bound CEL variables.
    fn variables(&self) -> &(Value, Value) {
        self.cache.get_or_init(|| {
            let mut alignment = HashMap::new();
            if let Some(alignment_id) = &self.alignment_id {
                alignment.insert("id", Value::String(Arc::new(alignment_id.clone())));
            }
            alignment.insert("index", Value::Int(self.alignment_index));
            if let Some(alignment_type) = &self.alignment_type {
                alignment.insert("type", Value::String(Arc::new(alignment_type.clone())));
            }
            alignment.insert("kind", Value::String(Arc::new(self.alignment_kind.clone())));

            let mut window = HashMap::new();
            window.insert("id", Value::String(Arc::new(self.window_id.clone())));

            (alignment.into(), window.into())
        })
    }
}

/// Per-firing node bindings. `None` for table-level conditions.
#[derive(Debug, Clone)]
pub struct DtNodeBindings {
    pub name: String,
    /// `xml:id`, `""` when the node has none.
    pub id: String,
    /// The node's durable id; `None` only for a text node.
    pub durable_id: Option<String>,
    /// Attribute map incl. `xml:id`; `attr(…)` reads it.
    pub attrs: Arc<HashMap<String, String>>,
    /// Per milestone kind the table looks up, the attributes of its last
    /// occurrence strictly before the node, in its file;
    /// `milestone(…)` and the `milestone` value part read it. A kind
    /// with no preceding occurrence is absent.
    pub milestones: Arc<HashMap<String, HashMap<String, String>>>,
    /// Per relation lookup the condition makes ([`relation_calls`]), the
    /// `attr` values of the matching relatives; a relative without the
    /// attribute contributes nothing. A call absent from the map reads
    /// as no relatives.
    pub relations: Arc<HashMap<RelationCall, Vec<String>>>,
    /// The images governing the node, in anchor then image order; bound only
    /// for a table or band that paints an `iiif_image` part, empty otherwise.
    pub images: Arc<[BoundImage]>,
}

/// The context-free half of the evaluation environment, built once.
///
/// The functions registered by `register_static_functions` close over
/// nothing: they are pure functions of their arguments, so one
/// registration serves every firing of every condition in the process.
/// Registering them per call was ~33 ms per 100,000 evaluations — about
/// a third of the whole per-call context cost, for closures that are
/// identical every time.
///
/// The [`DYNAMIC_FUNCTIONS`] capture per-firing data and **cannot** live here. Nor can they be
/// added to the child scope: `Context::add_function` in cel 0.14 matches on
/// `Context::Root` and silently does nothing for a `Context::Child`, so
/// a child registration would compile, run, and leave the function
/// unresolvable — the condition would read `false` for a reason nothing
/// reports. They are registered on a per-call root instead, which is
/// why [`eval_in_grid`](CompiledCondition::eval_in_grid) still builds
/// one when it needs them.
/// Register the context-free functions on a root context.
///
/// One writer of this list. It has to be applied twice — once to the
/// shared [`static_root`], and again to the per-call root a condition
/// gets when it also needs the data-capturing functions — and a
/// function added to only one of those would be unresolvable
/// in exactly half the conditions, reading `false` with nothing
/// reported.
fn register_static_functions(c: &mut Context<'_>) {
    c.add_function("matches", dt_matches);
    c.add_function("startsWith", dt_starts_with);
    c.add_function("endsWith", dt_ends_with);
    c.add_function("num", dt_num);
    c.add_function("exists", |s: Arc<String>| -> bool { !s.is_empty() });
    c.add_function("seg", dt_seg);
    c.add_function("hasToken", |s: Arc<String>, t: Arc<String>| -> bool { has_token(&s, &t) });
}

/// Whether `token` is non-empty and one of the tokens of `s`, split on
/// XML whitespace (space, tab, line feed, carriage return) only.
fn has_token(s: &str, token: &str) -> bool {
    !token.is_empty() && s.split([' ', '\t', '\n', '\r']).any(|t| !t.is_empty() && t == token)
}

/// Register the four relation functions for one subject-pair: `"node"`
/// reads `node`'s facts, `"entry"` reads `entry`'s; a missing subject has
/// no relatives.
fn register_relation_functions(
    context: &mut Context<'_>,
    node: Option<&DtNodeBindings>,
    entry: Option<&DtNodeBindings>,
) {
    let node = node.map(|n| Arc::clone(&n.relations)).unwrap_or_default();
    let entry = entry.map(|n| Arc::clone(&n.relations)).unwrap_or_default();
    for (name, relation, token) in [
        ("hasDescendant", Relation::Descendant, false),
        ("hasDescendantToken", Relation::Descendant, true),
        ("hasAncestor", Relation::Ancestor, false),
        ("hasAncestorToken", Relation::Ancestor, true),
    ] {
        let node = Arc::clone(&node);
        let entry = Arc::clone(&entry);
        context.add_function(
            name,
            move |subject: Arc<String>, element: Arc<String>, attr: Arc<String>, value: Arc<String>| -> bool {
                let facts = match RelationSubject::from_literal(&subject) {
                    Some(RelationSubject::Node) => &node,
                    Some(RelationSubject::Entry) => &entry,
                    None => return false,
                };
                let call = RelationCall {
                    relation,
                    element: element.to_string(),
                    attr: attr.to_string(),
                };
                facts.get(&call).is_some_and(|values| {
                    values.iter().any(|v| if token { has_token(v, &value) } else { *v == *value })
                })
            },
        );
    }
}

fn static_root() -> &'static Context<'static> {
    static ROOT: once_cell::sync::Lazy<Context<'static>> = once_cell::sync::Lazy::new(|| {
        let mut c = Context::empty();
        register_static_functions(&mut c);
        c
    });
    &ROOT
}

impl CompiledCondition {
    /// Evaluate for one firing. Any error — compile failure, unknown
    /// reference, type mismatch, `num("")` — and any non-boolean
    /// result is `false`.
    pub fn eval(&self, env: &DtConditionEnv, node: Option<&DtNodeBindings>) -> bool {
        self.evaluate(env, node, None, None)
    }

    /// Evaluate for one firing whose condition also reads an entry node
    /// (`entryAttr(…)`, the `"entry"` relation subject). With no entry
    /// those read `""` and `false`.
    pub fn eval_with_entry(
        &self,
        env: &DtConditionEnv,
        node: Option<&DtNodeBindings>,
        entry: Option<&DtNodeBindings>,
    ) -> bool {
        self.evaluate(env, node, None, entry)
    }

    /// Evaluate for one firing on a driven grid, where the cell knows
    /// its column, row and window ([`DtGridBindings`]).
    ///
    /// Same rule as [`eval`](Self::eval) for everything else — this
    /// only adds bindings, so a condition naming none of them behaves
    /// identically either way.
    pub fn eval_in_grid(
        &self,
        env: &DtConditionEnv,
        node: Option<&DtNodeBindings>,
        grid: Option<&DtGridBindings>,
    ) -> bool {
        self.evaluate(env, node, grid, None)
    }

    fn evaluate(
        &self,
        env: &DtConditionEnv,
        node: Option<&DtNodeBindings>,
        grid: Option<&DtGridBindings>,
        entry: Option<&DtNodeBindings>,
    ) -> bool {
        let Some(program) = &self.program else {
            return false;
        };
        // Where this firing's functions have to live.
        //
        // `Context::add_function` in cel 0.14 matches on
        // `Context::Root` and **silently does nothing** for a
        // `Context::Child`. So a condition that calls one of the
        // [`DYNAMIC_FUNCTIONS`] needs a root of its own — on a child they would
        // compile, run, and be unresolvable, and the condition would
        // read `false` for a reason nothing reports.
        //
        // A condition that calls none of them takes the cheap path: a
        // child of the shared root, which already carries the
        // context-free functions. That is the common case — most
        // conditions are comparisons over `node.*` and `alignment.*` —
        // and it saves registering those closures per firing.
        let mut context = if self.uses_dynamic_functions {
            let mut own = Context::empty();
            register_static_functions(&mut own);
            own
        } else {
            static_root().new_inner_scope()
        };

        // Bindings. `chunk` is bound only when the render has a
        // sequential-chunk position; for a unit-scoped cell it is
        // absent, so `chunk.index` is an unknown reference and the
        // condition is false rather than reading a guessed position.
        if let Some(chunk_index) = env.chunk_index {
            let mut chunk = HashMap::new();
            chunk.insert("index", Value::Int(chunk_index));
            context.add_variable_from_value("chunk", chunk);
        }
        if let Some(file_name) = &env.file_name {
            let mut file = HashMap::new();
            file.insert("name", Value::String(Arc::new(file_name.clone())));
            context.add_variable_from_value("file", file);
        }
        if let Some(node) = node {
            let mut n = HashMap::new();
            n.insert("name", Value::String(Arc::new(node.name.clone())));
            n.insert("id", Value::String(Arc::new(node.id.clone())));
            context.add_variable_from_value("node", n);
        }
        if let Some(grid) = grid {
            if let Some((column_id, column_index)) = &grid.column {
                let mut column = HashMap::new();
                column.insert("id", Value::String(Arc::new(column_id.clone())));
                column.insert("index", Value::Int(*column_index));
                context.add_variable_from_value("column", column);
            }

            // Built once per alignment; see `DtGridBindings::cache`.
            let (alignment, window) = grid.variables();
            context.add_variable_from_value("alignment", alignment.clone());
            context.add_variable_from_value("window", window.clone());
        }

        // The [`DYNAMIC_FUNCTIONS`]: only a condition calling one has a
        // root of its own to register them on.
        if self.uses_dynamic_functions {
            let params = Arc::clone(&env.params);
            context.add_function("param", move |name: Arc<String>| -> String {
                params.get(name.as_str()).cloned().unwrap_or_default()
            });
            if let Some(node) = node {
                let attrs = Arc::clone(&node.attrs);
                context.add_function("attr", move |name: Arc<String>| -> String {
                    attrs.get(name.as_str()).cloned().unwrap_or_default()
                });
                let milestones = Arc::clone(&node.milestones);
                context.add_function("milestone", move |kind: Arc<String>, attr: Arc<String>| -> String {
                    milestones
                        .get(kind.as_str())
                        .and_then(|attrs| attrs.get(attr.as_str()))
                        .cloned()
                        .unwrap_or_default()
                });
            }
            context.add_function("entryAttr", {
                let attrs = entry.map(|e| Arc::clone(&e.attrs)).unwrap_or_default();
                move |name: Arc<String>| -> String { attrs.get(name.as_str()).cloned().unwrap_or_default() }
            });
            register_relation_functions(&mut context, node, entry);
            // `colName("wA")` / `colId("wA")` — a band guard asking one
            // column of its alignment what it holds. Two flat functions
            // rather than one returning a struct: the condition language
            // carries scalars only.
            //
            // A function rather than a bare `wA.name` variable because a
            // witness `@xml:id` may contain `-` or `.`, which no
            // identifier grammar accepts — and a binding that breaks on
            // a legal id is worse than a slightly longer one.
            //
            // A column the alignment does not declare, or one holding a
            // declared absence, answers `""`. The guard then reads false
            // rather than erroring, which is what lets
            // `colName("wA") == "head" || colName("wB") == "head"` work
            // on a file where only some witnesses encode a header.
            if let Some(grid) = grid {
                let by_name: HashMap<String, String> = grid
                    .columns
                    .iter()
                    .map(|(col_id, node)| (col_id.clone(), node.as_ref().map(|n| n.name.clone()).unwrap_or_default()))
                    .collect();
                context.add_function("colName", move |col_id: Arc<String>| -> String {
                    by_name.get(col_id.as_str()).cloned().unwrap_or_default()
                });

                let by_id: HashMap<String, String> = grid
                    .columns
                    .iter()
                    .map(|(col_id, node)| (col_id.clone(), node.as_ref().map(|n| n.id.clone()).unwrap_or_default()))
                    .collect();
                context.add_function("colId", move |col_id: Arc<String>| -> String {
                    by_id.get(col_id.as_str()).cloned().unwrap_or_default()
                });
            }
        }
        matches!(program.execute(&context), Ok(Value::Bool(true)))
    }
}

/// `matches(s, re)` and `s.matches(re)` — one semantics: `regex`-crate
/// syntax, unanchored search, case-sensitive (Appendix A).
fn dt_matches(This(this): This<Arc<String>>, pattern: Arc<String>) -> Result<bool, ExecutionError> {
    match Regex::new(&pattern) {
        Ok(re) => Ok(re.is_match(&this)),
        Err(e) => Err(ExecutionError::function_error("matches", e)),
    }
}

fn dt_starts_with(This(this): This<Arc<String>>, prefix: Arc<String>) -> bool {
    this.starts_with(prefix.as_str())
}

fn dt_ends_with(This(this): This<Arc<String>>, suffix: Arc<String>) -> bool {
    this.ends_with(suffix.as_str())
}

/// `num(s)` — f64 or error (⇒ condition false). The v1 numeric model
/// is f64 only.
fn dt_num(This(this): This<Arc<String>>) -> Result<f64, ExecutionError> {
    this.trim().parse::<f64>().map_err(|e| ExecutionError::function_error("num", e))
}

/// `seg(s, sep, i)` — split-and-index. Python-style negative indices;
/// out-of-range ⇒ `""`.
fn dt_seg(This(this): This<Arc<String>>, sep: Arc<String>, index: i64) -> String {
    let parts: Vec<&str> = this.split(sep.as_str()).collect();
    let len = parts.len() as i64;
    let i = if index < 0 { len + index } else { index };
    if (0..len).contains(&i) {
        parts[i as usize].to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relation_functions_are_listed_everywhere_they_must_be() {
        for name in RELATION_FUNCTIONS {
            assert!(FUNCTIONS.contains(name), "{name} missing from FUNCTIONS");
            assert!(BOOLEAN_FUNCTIONS.contains(name), "{name} missing from BOOLEAN_FUNCTIONS");
            assert!(DYNAMIC_FUNCTIONS.contains(name), "{name} missing from DYNAMIC_FUNCTIONS");
        }
        assert!(FUNCTIONS.contains(&"entryAttr"));
        assert!(DYNAMIC_FUNCTIONS.contains(&"entryAttr"));
    }
}
