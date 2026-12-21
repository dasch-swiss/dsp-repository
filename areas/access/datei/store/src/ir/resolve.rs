//! pointer resolution.
//!
//! `IrDb::resolve_references` drains every `pending_pointers` row,
//! classifies each token, expands `prefixDef` prefixes, then writes one
//! `ref_edges` row per pointer (resolved or unresolved). One TX per call.
//!
//! Token classification follows precisely:
//!
//! 0. External URL (`http(s)://`, `mailto:`, `ftp://`) — matched FIRST, before prefix expansion, so
//!    a genuine URL (which contains `://`, or is a `mailto:`) is not mistaken for a `prefix:rest`
//!    token. Recorded as an **external link**: `target_unresolved = 0` with the URL in
//!    `target_external_path`, never resolved and never listed as unresolved (we have no authority
//!    over external targets). A bare `ident:rest` token *without* `//` still falls through to step
//!    1, so a real `<prefixDef ident="…">` is unaffected.
//! 1. Prefix expansion. The regex `^([A-Za-z_][\w-]*):(.+)$` matches scheme-shaped tokens that do
//!    NOT start with `#`. If the local `prefix_defs` table has a matching `ident`, the token is
//!    rewritten with `match_pattern` captures expanded into `replacement_pattern`. The expanded
//!    token is then re-classified through steps below (no recursion) — and if expansion itself
//!    produces a URL, step 2 catches it as external.
//! 2. URL-like after expansion — same external-link classification as step 0; reached only when a
//!    `<prefixDef>` expands to a URL.
//! 3. Same-file fragment (`#frag`) — looks up `nodes` by `xml_id` with `xml_id_collision = 0`
//!    (first occurrence wins). An id the file does not hold is looked up in the project's declared
//!    registers ([`super::registers`]): one match resolves with `resolved_by = "register"`, an id
//!    held more than once is unresolved `ambiguous_register`, none is unresolved `no_xml_id`.
//! 4. Cross-file `path[#frag]` — splits on `#`. `path` is the byte-exact `original_path` registered
//!    in `source_files`. If the file is missing the reason is `unregistered_path`; if it is
//!    deregistered (`registered = 0`) the reason is `deregistered`. Empty fragment resolves to the
//!    file's element root.
//! 5. Bare-token `xml:id` fallback — a fragment-less token that matched no path is looked up as an
//!    `xml:id` in the **same file**, so a bare generated id behaves like its `#`-prefixed form.
//!    Runs only after both path strategies fail, so it never redirects a pointer a real path would
//!    have matched; a hit records `resolved_by = "xml_id"`.
//!
//! A resolved token's target is therefore an element carrying an `xml:id`
//! or a file's root element; `viewer::back_links::nameable` looks up
//! referrers only for those, so a new kind of target extends it too.
//!
//! Pointer-config rebuild is exposed as
//! `rebuild_after_pointer_config_change`, which deletes ref_edges,
//! repopulates `pending_pointers` from `attributes`, then runs
//! `resolve_references` — no XML re-parse.
//!
//! ## Two-stage cross-file resolution
//!
//! Cross-file pointers (`path[#frag]`) now always attempt BOTH
//! resolution strategies and prefer the one that resolves:
//!
//! 1. **relative-to-source** — `compute_relative_to_source` joins the pointer's `path` against the
//!    parent directory of the source file's `original_path`, collapsing `.` and `..` segments, then
//!    looks up `source_files.original_path` for the joined string.
//! 2. **root-relative** — `normalize_root_relative` treats `path` as relative to the project's
//!    `files/` root (the upload tree root). Leading `./` is stripped, `.` segments collapsed; a
//!    token that starts with `..` cannot escape root and yields no candidate.
//!
//! If both strategies match the same `source_files.id` → resolve to
//! that file. If they match different files → prefer relative,
//! store the root match in `alternate_target_node_id` for the
//! report of unresolved references. If only one matches → resolve to that one.
//! If neither matches → unresolved with reason `unregistered_path`.
//!
//! The `ref_edges` diagnostic columns are populated by every resolve:
//!
//! - `resolved_by`              — `'rel'` or `'root'` for matched cross-file rows, `NULL` otherwise
//! - `alternate_target_node_id` — the runner-up's root node id when both strategies matched
//!   different files, `NULL` otherwise
//! - `raw_target`               — the pointer's original raw string with fragment stripped, for the
//!   report of unresolved references
//!
//!   pointer resolution.
//!
//! `IrDb::resolve_references` drains every `pending_pointers` row,
//! classifies each token, expands `prefixDef` prefixes, then writes one
//! `ref_edges` row per pointer (resolved or unresolved). One TX per call.
//!
//! Token classification follows precisely:
//!
//! 0. External URL (`http(s)://`, `mailto:`, `ftp://`) — matched FIRST, before prefix expansion, so
//!    a genuine URL (which contains `://`, or is a `mailto:`) is not mistaken for a `prefix:rest`
//!    token. Recorded as an **external link**: `target_unresolved = 0` with the URL in
//!    `target_external_path`, never resolved and never listed as unresolved (we have no authority
//!    over external targets). A bare `ident:rest` token *without* `//` still falls through to step
//!    1, so a real `<prefixDef ident="…">` is unaffected.
//! 1. Prefix expansion. The regex `^([A-Za-z_][\w-]*):(.+)$` matches scheme-shaped tokens that do
//!    NOT start with `#`. If the local `prefix_defs` table has a matching `ident`, the token is
//!    rewritten with `match_pattern` captures expanded into `replacement_pattern`. The expanded
//!    token is then re-classified through steps below (no recursion) — and if expansion itself
//!    produces a URL, step 2 catches it as external.
//! 2. URL-like after expansion — same external-link classification as step 0; reached only when a
//!    `<prefixDef>` expands to a URL.
//! 3. Same-file fragment (`#frag`) — looks up `nodes` by `xml_id` with `xml_id_collision = 0`
//!    (first occurrence wins). An id the file does not hold is looked up in the project's declared
//!    registers ([`super::registers`]): one match resolves with `resolved_by = "register"`, an id
//!    held more than once is unresolved `ambiguous_register`, none is unresolved `no_xml_id`.
//! 4. Cross-file `path[#frag]` — splits on `#`. `path` is the byte-exact `original_path` registered
//!    in `source_files`. If the file is missing the reason is `unregistered_path`; if it is
//!    deregistered (`registered = 0`) the reason is `deregistered`. Empty fragment resolves to the
//!    file's element root.
//! 5. Bare-token `xml:id` fallback — a fragment-less token that matched no path is looked up as an
//!    `xml:id` in the **same file**, so a bare generated id behaves like its `#`-prefixed form.
//!    Runs only after both path strategies fail, so it never redirects a pointer a real path would
//!    have matched; a hit records `resolved_by = "xml_id"`.
//!
//! A resolved token's target is therefore an element carrying an `xml:id`
//! or a file's root element; `viewer::back_links::nameable` looks up
//! referrers only for those, so a new kind of target extends it too.
//!
//! Pointer-config rebuild is exposed as
//! `rebuild_after_pointer_config_change`, which deletes ref_edges,
//! repopulates `pending_pointers` from `attributes`, then runs
//! `resolve_references` — no XML re-parse.
//!
//! ## Two-stage cross-file resolution
//!
//! Cross-file pointers (`path[#frag]`) now always attempt BOTH
//! resolution strategies and prefer the one that resolves:
//!
//! 1. **relative-to-source** — `compute_relative_to_source` joins the pointer's `path` against the
//!    parent directory of the source file's `original_path`, collapsing `.` and `..` segments, then
//!    looks up `source_files.original_path` for the joined string.
//! 2. **root-relative** — `normalize_root_relative` treats `path` as relative to the project's
//!    `files/` root (the upload tree root). Leading `./` is stripped, `.` segments collapsed; a
//!    token that starts with `..` cannot escape root and yields no candidate.
//!
//! If both strategies match the same `source_files.id` → resolve to
//! that file. If they match different files → prefer relative,
//! store the root match in `alternate_target_node_id` for the
//! report of unresolved references. If only one matches → resolve to that one.
//! If neither matches → unresolved with reason `unregistered_path`.
//!
//! The `ref_edges` diagnostic columns are populated by every resolve:
//!
//! - `resolved_by`              — `'rel'` or `'root'` for matched cross-file rows, `NULL` otherwise
//! - `alternate_target_node_id` — the runner-up's root node id when both strategies matched
//!   different files, `NULL` otherwise
//! - `raw_target`               — the pointer's original raw string with fragment stripped, for the
//!   report of unresolved references

use std::collections::HashMap;

use regex::Regex;
use rusqlite::{params, Connection};

use super::error::IrError;

/// One resolved/unresolved classification of a single pointer token.
///
/// Cross-file matches carry the two-stage diagnostic fields
/// (`resolved_by` + `alternate_target_node_id` + `raw_target`); the
/// same-file fragment branch (`#frag`) leaves all three `None`.
pub enum Classification {
    Resolved {
        target_node_id: i64,
        /// `Some("rel")` or `Some("root")` for cross-file matches,
        /// `Some("xml_id")` for a bare token that matched a same-file
        /// `xml:id` after both path strategies failed. `None` for
        /// same-file fragment matches.
        resolved_by: Option<&'static str>,
        /// `Some(node_id)` only when BOTH strategies matched and they
        /// pointed at different `source_files` rows. Carries the
        /// runner-up's element-root `node_id`.
        alternate_target_node_id: Option<i64>,
        /// The pointer's raw `path[#frag]` string (post-prefix-
        /// expansion). Persisted for the unresolved-references report so the
        /// operator sees what was attempted, not the post-resolution
        /// normalised path.
        raw_target: Option<String>,
    },
    Unresolved {
        reason: &'static str,
        external: String,
        raw_target: Option<String>,
    },
    /// A pointer to an external URL (`http(s)://`, `mailto:`, `ftp://`).
    /// We have no authority over these targets and never resolve them,
    /// but they are **not** a load problem either — so the edge is
    /// recorded with `target_unresolved = 0` and the URL in
    /// `target_external_path`, keeping it out of the unresolved-refs
    /// report (`list_unresolved_refs_for_view`, which lists `target_unresolved = 1` rows).
    External { url: String },
}

/// Compiled regex cache for `<prefixDef>` `match_pattern`s, keyed by
/// `(source_file_id, ident)`. Built lazily on first access; entries are
/// cheap (one Regex each) so we don't bother with weak refs.
struct PrefixDef {
    match_re: Regex,
    replacement_pattern: String,
}

/// Lazy per-file prefix cache. Loads each `(source_file_id, ident)` row
/// from `prefix_defs` once.
pub struct PrefixCache<'c> {
    /// `(source_file_id, ident)` -> compiled prefix def.
    /// `None` value means "queried but not found" — avoids repeated
    /// SELECTs for the same missing key.
    cache: HashMap<(i64, String), Option<PrefixDef>>,
    conn: &'c Connection,
}

impl<'c> PrefixCache<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        Self { cache: HashMap::new(), conn }
    }

    /// Returns Some(&PrefixDef) if the file has a `<prefixDef>` with
    /// `ident`; None if not (cached either way).
    fn get(&mut self, source_file_id: i64, ident: &str) -> Result<Option<&PrefixDef>, IrError> {
        let key = (source_file_id, ident.to_string());
        if !self.cache.contains_key(&key) {
            let row: Option<(String, String)> = self
                .conn
                .query_row(
                    "SELECT match_pattern, replacement_pattern FROM prefix_defs \
                     WHERE source_file_id = ?1 AND ident = ?2",
                    params![source_file_id, ident],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            let entry = match row {
                None => None,
                Some((match_pattern, replacement_pattern)) => {
                    let match_re = Regex::new(&match_pattern)?;
                    Some(PrefixDef { match_re, replacement_pattern })
                }
            };
            self.cache.insert(key.clone(), entry);
        }
        Ok(self.cache.get(&key).and_then(|o| o.as_ref()))
    }
}

/// Compile-once regex for the `ident:rest` shape used by step 1.
/// Anchored on both ends; `ident` is `[A-Za-z_][\w-]*`.
fn prefix_regex() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^([A-Za-z_][\w-]*):(.+)$").unwrap())
}

/// Returns true for tokens we treat as an external link (matched both
/// before prefix expansion and after, on the expanded form).
///
/// `http`/`https`/`ftp` require `://`, which a `prefix:rest` token never
/// carries, so they can't collide with a `<prefixDef>` ident. `mailto:`
/// has no `//`, so — because URL detection runs *before* prefix
/// expansion — `mailto` is effectively a reserved ident: a hypothetical
/// `<prefixDef ident="mailto">` would be shadowed. That trade-off is
/// deliberate (a real `mailto:` link is far likelier than a `mailto`
/// prefix). The render links only some of these schemes
/// (`viewer::destinations::external_kind`).
fn looks_like_url(token: &str) -> bool {
    token.starts_with("http://")
        || token.starts_with("https://")
        || token.starts_with("mailto:")
        || token.starts_with("ftp://")
}

/// Single-token classifier. Implements in source order:
/// prefix expansion (A) -> URL detection (B) -> same-file fragment (C)
/// -> cross-file path (D).
pub fn classify_token(
    tx: &Connection,
    source_file_id: i64,
    raw_token: &str,
    paths: &HashMap<String, SourceMeta>,
    registers: &[i64],
    prefix_cache: &mut PrefixCache<'_>,
) -> Result<Classification, IrError> {
    // The original token is what we store in target_external_path on
    // every Unresolved branch — preserves the user's input for
    // diagnostics regardless of intermediate expansions.
    let original = raw_token.to_string();

    // --- Step 0: external URL. A bare `https://…`/`http://…`/`mailto:`/
    // `ftp://` target points outside the corpus; we have no authority
    // over it and never resolve it. Classify it here, BEFORE prefix
    // expansion — otherwise `prefix_regex` matches `https` as a prefix
    // ident, fails to find a `<prefixDef>`, and mislabels the URL as an
    // unresolved `unknown_prefix` edge (which then clutters the
    // unresolved-references report). External links are recorded but not flagged
    // unresolved.
    if looks_like_url(raw_token) {
        return Ok(Classification::External { url: original });
    }

    // --- Step A: prefix expansion (only if the token is NOT a fragment).
    let mut current = raw_token.to_string();
    if !current.starts_with('#') {
        if let Some(caps) = prefix_regex().captures(&current) {
            let ident = caps.get(1).unwrap().as_str();
            let value = caps.get(2).unwrap().as_str().to_string();
            match prefix_cache.get(source_file_id, ident)? {
                None => {
                    return Ok(Classification::Unresolved {
                        reason: "unknown_prefix",
                        external: original,
                        raw_target: None,
                    });
                }
                Some(def) => match def.match_re.captures(&value) {
                    None => {
                        return Ok(Classification::Unresolved {
                            reason: "prefix_no_match",
                            external: original,
                            raw_target: None,
                        });
                    }
                    Some(caps) => {
                        // Substitute $1..$N into replacement_pattern.
                        let mut expanded = String::new();
                        caps.expand(&def.replacement_pattern, &mut expanded);
                        current = expanded;
                    }
                },
            }
        }
    }

    // --- Step B: URL-like (after prefix expansion). Bare URLs are
    // already handled by Step 0; this catches a `<prefixDef>` that
    // *expands* to a URL. Either way it's an external link we don't
    // resolve — classify it the same as a bare URL.
    if looks_like_url(&current) {
        return Ok(Classification::External { url: original });
    }

    // --- Step C: same-file fragment, then the declared registers.
    if let Some(frag) = current.strip_prefix('#') {
        if let Some(hit) = lookup_xmlid(tx, source_file_id, frag)? {
            return Ok(hit);
        }
        return Ok(match super::registers::lookup(tx, registers, frag)? {
            super::registers::Lookup::One(node) => Classification::Resolved {
                target_node_id: node.0,
                resolved_by: Some("register"),
                alternate_target_node_id: None,
                raw_target: None,
            },
            super::registers::Lookup::Ambiguous => Classification::Unresolved {
                reason: "ambiguous_register",
                external: original,
                raw_target: None,
            },
            super::registers::Lookup::None => {
                Classification::Unresolved { reason: "no_xml_id", external: original, raw_target: None }
            }
        });
    }

    // --- Step D: cross-file `path[#frag]`. We split on the FIRST `#`.
    // Try BOTH relative-to-source AND root-relative
    // strategies and prefer the one that resolves. See
    // `resolve_cross_file` for the merge rules.
    let (path, frag) = match current.split_once('#') {
        Some((p, f)) => (p.to_string(), Some(f.to_string())),
        None => (current.clone(), None),
    };

    // Pull the source file's own original_path so we can compute
    // relative-to-source candidates. If the row vanished mid-resolve
    // (shouldn't happen inside the same TX) fall back to root-only.
    let source_original_path: Option<String> = tx
        .query_row(
            "SELECT original_path FROM source_files WHERE id = ?1",
            params![source_file_id],
            |r| r.get(0),
        )
        .ok();

    let outcome = resolve_cross_file(source_original_path.as_deref(), &path, paths);

    let (meta, resolved_by, alternate_target_node_id) = match outcome {
        CrossFileOutcome::Unmatched => {
            // Last resort: a bare token that matches an `xml:id` in the
            // SAME file. Some TEI exports write `@target` as a bare
            // generated id (`<ptr target="comment.doku.35.902.011.01.NR0004"/>`
            // pointing at `<note xml:id="comment.doku…">` further down the
            // file) where the spec wants `#`-prefixed. Both path
            // strategies have definitively failed by here, so this can
            // only turn an `unregistered_path` into a hit — never
            // redirect a pointer a real path would have matched.
            //
            // Same-file scope is the only defensible one: a bare token
            // carries no file component, so this makes it behave exactly
            // like `#token` (step 3) rather than adding a corpus-wide
            // id search. `resolved_by = "xml_id"` records the leniency
            // so it stays auditable instead of silent.
            //
            // Only a fragment-less token qualifies — `a.xml#frag` names
            // a file explicitly, and an id containing `#` cannot exist.
            if frag.is_none() {
                if let Some(Classification::Resolved { target_node_id, .. }) = lookup_xmlid(tx, source_file_id, &path)?
                {
                    return Ok(Classification::Resolved {
                        target_node_id,
                        resolved_by: Some("xml_id"),
                        alternate_target_node_id: None,
                        raw_target: Some(path),
                    });
                }
            }
            return Ok(Classification::Unresolved {
                reason: "unregistered_path",
                external: original,
                raw_target: Some(path),
            });
        }
        CrossFileOutcome::Matched { chosen, resolved_by, alternate_root_id } => {
            let alt_node_id = match alternate_root_id {
                None => None,
                Some(alt_sf_id) => tx
                    .query_row(
                        "SELECT id FROM nodes WHERE source_file_id = ?1 AND parent_id IS NULL \
                         AND kind = 'element'",
                        params![alt_sf_id],
                        |r| r.get::<_, i64>(0),
                    )
                    .ok(),
            };
            (chosen, resolved_by, alt_node_id)
        }
    };

    if !meta.registered {
        return Ok(Classification::Unresolved {
            reason: "deregistered",
            external: original,
            raw_target: Some(path),
        });
    }

    let raw_target = Some(path.clone());

    match frag.as_deref() {
        None | Some("") => {
            // Empty fragment -> file root.
            let root: Option<i64> = tx
                .query_row(
                    "SELECT id FROM nodes WHERE source_file_id = ?1 AND parent_id IS NULL \
                     AND kind = 'element'",
                    params![meta.id],
                    |r| r.get(0),
                )
                .ok();
            match root {
                Some(target_node_id) => Ok(Classification::Resolved {
                    target_node_id,
                    resolved_by: Some(resolved_by),
                    alternate_target_node_id,
                    raw_target,
                }),
                None => Ok(Classification::Unresolved { reason: "no_xml_id", external: original, raw_target }),
            }
        }
        Some(frag) => {
            let resolved = lookup_xmlid(tx, meta.id, frag)?;
            match resolved {
                Some(Classification::Resolved { target_node_id, .. }) => Ok(Classification::Resolved {
                    target_node_id,
                    resolved_by: Some(resolved_by),
                    alternate_target_node_id,
                    raw_target,
                }),
                _ => Ok(Classification::Unresolved { reason: "no_xml_id", external: original, raw_target }),
            }
        }
    }
}

/// Look up a node by `(source_file_id, xml_id)` with `xml_id_collision = 0`
/// (first occurrence wins). Returns Some(Resolved) or None.
///
/// Same-file fragments never carry the two-stage diagnostics, so
/// `resolved_by`, `alternate_target_node_id` and `raw_target` are all
/// `None` here. The cross-file caller re-wraps the result with its own
/// metadata.
fn lookup_xmlid(tx: &Connection, source_file_id: i64, fragment: &str) -> Result<Option<Classification>, IrError> {
    let id: Option<i64> = tx
        .query_row(
            "SELECT id FROM nodes \
             WHERE source_file_id = ?1 AND xml_id = ?2 AND xml_id_collision = 0",
            params![source_file_id, fragment],
            |r| r.get(0),
        )
        .ok();
    Ok(id.map(|target_node_id| Classification::Resolved {
        target_node_id,
        resolved_by: None,
        alternate_target_node_id: None,
        raw_target: None,
    }))
}

/// Per-source-file metadata used by the cross-file branch (D).
#[derive(Clone, Copy)]
pub struct SourceMeta {
    pub id: i64,
    pub registered: bool,
}

/// Outcome of two-stage cross-file path matching.
///
/// `Matched` carries the chosen `SourceMeta`, the strategy that won
/// (`"rel"` or `"root"`), and — when both strategies matched
/// different files — the `source_files.id` of the runner-up. Callers
/// translate that id into an element-root `node_id` for storage in
/// `ref_edges.alternate_target_node_id`.
enum CrossFileOutcome {
    Unmatched,
    Matched {
        chosen: SourceMeta,
        resolved_by: &'static str,
        alternate_root_id: Option<i64>,
    },
}

/// Two-stage cross-file resolver.
///
/// Always attempts BOTH `compute_relative_to_source` and
/// `normalize_root_relative`, then merges:
///
/// - Neither matches → `Unmatched`.
/// - Only rel matches → `Matched { resolved_by: "rel" }`.
/// - Only root matches → `Matched { resolved_by: "root" }`.
/// - Both match SAME `source_files.id` → `Matched { resolved_by: "rel" }` (relative wins ties; no
///   alternate needed).
/// - Both match DIFFERENT ids → `Matched { resolved_by: "rel", alternate_root_id:
///   Some(root_match_id) }` so the unresolved-references report can surface the runner-up.
///
/// `source_original_path` may be `None` if the source file has no
/// registered path (defensive; in practice resolve runs inside the
/// same TX that registered it). When `None` only the root-relative
/// strategy is attempted.
fn resolve_cross_file(
    source_original_path: Option<&str>,
    raw_target_path: &str,
    paths: &HashMap<String, SourceMeta>,
) -> CrossFileOutcome {
    let rel_candidate = source_original_path.and_then(|sp| compute_relative_to_source(sp, raw_target_path));
    let root_candidate = normalize_root_relative(raw_target_path);

    let rel_meta = rel_candidate.as_ref().and_then(|p| paths.get(p)).copied();
    let root_meta = root_candidate.as_ref().and_then(|p| paths.get(p)).copied();

    match (rel_meta, root_meta) {
        (None, None) => CrossFileOutcome::Unmatched,
        (Some(rel), None) => CrossFileOutcome::Matched { chosen: rel, resolved_by: "rel", alternate_root_id: None },
        (None, Some(root)) => CrossFileOutcome::Matched { chosen: root, resolved_by: "root", alternate_root_id: None },
        (Some(rel), Some(root)) => {
            let alt = if rel.id == root.id { None } else { Some(root.id) };
            CrossFileOutcome::Matched { chosen: rel, resolved_by: "rel", alternate_root_id: alt }
        }
    }
}

/// Compute the relative-to-source candidate for a cross-file pointer.
///
/// Joins `raw_target` against the parent directory of `source_path`
/// using forward-slash separators, then collapses `.` and `..`
/// segments. Backslashes in the target are normalised to forward
/// slashes (defensive; load already stores `original_path` with
/// forward slashes).
///
/// Returns `None` if the joined path would escape the upload root
/// (`..` segments that pop past the start of the path).
///
/// Examples (with `source_path = "letters/letter-001.xml"`):
/// - `"refs/people.xml"` → `Some("letters/refs/people.xml")`
/// - `"../shared/notes.xml"` → `Some("shared/notes.xml")`
/// - `"./sibling.xml"` → `Some("letters/sibling.xml")`
/// - `"../../escape.xml"` → `None` (escapes root)
pub fn compute_relative_to_source(source_path: &str, raw_target: &str) -> Option<String> {
    // Split source_path into parent segments (strip the filename).
    let source_norm = source_path.replace('\\', "/");
    let mut segments: Vec<&str> = source_norm.split('/').filter(|s| !s.is_empty()).collect();
    // Pop the filename (last segment) so we get the parent directory.
    segments.pop();

    // Append target segments, resolving . and ..
    let target_norm = raw_target.replace('\\', "/");
    for seg in target_norm.split('/').filter(|s| !s.is_empty()) {
        match seg {
            "." => continue,
            ".." => {
                if segments.is_empty() {
                    // Would escape upload root.
                    return None;
                }
                segments.pop();
            }
            other => segments.push(other),
        }
    }

    if segments.is_empty() {
        return None;
    }

    Some(segments.join("/"))
}

/// Compute the root-relative candidate for a cross-file pointer.
///
/// Treats `raw_target` as relative to the project's upload root
/// (i.e. the `files/` directory mirror). Normalises backslashes,
/// strips leading `./`, collapses `.` segments. A token that starts
/// with `..` cannot escape root → `None`.
///
/// Examples:
/// - `"refs/people.xml"` → `Some("refs/people.xml")`
/// - `"./refs/people.xml"` → `Some("refs/people.xml")`
/// - `"refs/./people.xml"` → `Some("refs/people.xml")`
/// - `"../escape.xml"` → `None`
pub fn normalize_root_relative(raw_target: &str) -> Option<String> {
    let normalised = raw_target.replace('\\', "/");
    let mut segments: Vec<&str> = Vec::new();
    for seg in normalised.split('/').filter(|s| !s.is_empty()) {
        match seg {
            "." => continue,
            ".." => {
                // Root-relative paths can never escape root.
                return None;
            }
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}
