//! The writes of `ir/spacing`; its reads are `datei_store`'s.
//!
//! Overrides correct the spacing an edition intends, never badly encoded
//! TEI: "Whitespace follows TEI" (`areas/access/datei/CONTEXT.md`).

use std::collections::BTreeMap;

pub use datei_store::ir::spacing::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;

/// Decide and write every gap the `marked` elements of a loaded file have
/// overrides for. A gap next to text is that text's edge space; a gap
/// between two tags is the following node's `ws_before`, or the parent's
/// `ws_trailing`.
pub(crate) fn apply(conn: &Connection, overrides: &Overrides, marked: Vec<Marked>) -> Result<(), IrError> {
    if marked.is_empty() {
        return Ok(());
    }
    let mut child_at =
        conn.prepare_cached("SELECT id, kind = 'text', text_value FROM nodes WHERE parent_id = ?1 AND ordinal = ?2")?;
    let mut last_child = conn.prepare_cached(
        "SELECT id, kind = 'text', text_value FROM nodes WHERE parent_id = ?1 \
         ORDER BY ordinal DESC LIMIT 1",
    )?;
    let mut set_text = conn.prepare_cached("UPDATE nodes SET text_value = ?1 WHERE id = ?2")?;
    let mut set_before = conn.prepare_cached("UPDATE nodes SET ws_before = ?1 WHERE id = ?2")?;
    let mut set_trailing = conn.prepare_cached("UPDATE nodes SET ws_trailing = ?1 WHERE id = ?2")?;
    let mut child = |parent: i64, ordinal: i64| -> Result<Option<Child>, IrError> {
        Ok(child_at
            .query_row(params![parent, ordinal], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?)
    };

    let mut gaps: BTreeMap<GapAt, Vec<Candidate>> = BTreeMap::new();
    for m in marked {
        let before = GapAt::Before { parent: m.parent_id, ordinal: m.ordinal };
        let entry = gaps.entry(before).or_default();
        entry.extend(m.before);
        entry.extend(m.moved_start.map(|s| (s, true)));

        let next = child(m.parent_id, m.ordinal + 1)?;
        let after = match next {
            Some(_) => GapAt::Before { parent: m.parent_id, ordinal: m.ordinal + 1 },
            None => GapAt::End { parent: m.parent_id },
        };
        let following = match &next {
            Some((_, true, Some(text))) => text.trim_start_matches(' ').to_string(),
            _ => String::new(),
        };
        let entry = gaps.entry(after).or_default();
        entry.extend(m.after);
        entry.extend(overrides.decided(&m.after_patterned, &following));
        entry.extend(m.moved_end.map(|s| (s, true)));
    }

    for (gap, candidates) in gaps {
        let Some(space) = resolve(&candidates) else {
            continue;
        };
        let (prev, next) = match gap {
            GapAt::Before { parent, ordinal } => (
                if ordinal > 0 { child(parent, ordinal - 1)? } else { None },
                child(parent, ordinal)?,
            ),
            GapAt::End { parent } => (
                last_child
                    .query_row(params![parent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .optional()?,
                None,
            ),
        };
        match (prev, next) {
            (Some((id, true, Some(text))), _) => {
                let trimmed = text.trim_end_matches(' ');
                let text = if space {
                    format!("{trimmed} ")
                } else {
                    trimmed.to_string()
                };
                set_text.execute(params![text, id])?;
            }
            (_, Some((id, true, Some(text)))) => {
                let trimmed = text.trim_start_matches(' ');
                let text = if space {
                    format!(" {trimmed}")
                } else {
                    trimmed.to_string()
                };
                set_text.execute(params![text, id])?;
            }
            (_, Some((id, false, _))) => {
                set_before.execute(params![gap_value(space).as_i64(), id])?;
            }
            (_, None) => {
                if let GapAt::End { parent } = gap {
                    set_trailing.execute(params![gap_value(space).as_i64(), parent])?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::types::{Position, SpacingOverride};

    #[test]
    fn the_most_specific_decides_and_no_space_wins_a_tie() {
        assert_eq!(resolve(&[]), None);
        assert_eq!(resolve(&[(0, true), (2, false)]), Some(false));
        assert_eq!(resolve(&[(2, true), (0, false)]), Some(true));
        assert_eq!(resolve(&[(1, true), (1, false)]), Some(false));
    }

    fn entry(selector: &str) -> SpacingOverride {
        SpacingOverride {
            selector: selector.into(),
            at: Some(Position::Before),
            space: Some(false),
            pattern: None,
            move_edges_out: false,
        }
    }

    #[test]
    fn an_entry_needs_a_decision_and_a_pattern_needs_at() {
        assert!(compile(&[entry("tei-ptr")]).is_ok());
        let only_at = SpacingOverride { space: None, ..entry("tei-ptr") };
        assert!(compile(&[only_at]).is_err());
        let nothing = SpacingOverride { at: None, space: None, ..entry("tei-ptr") };
        assert!(compile(&[nothing]).is_err());
        let pattern_alone = SpacingOverride {
            at: None,
            space: None,
            pattern: Some("x".into()),
            move_edges_out: true,
            ..entry("tei-quote")
        };
        assert!(compile(&[pattern_alone]).is_err());
        assert!(compile(&[entry("ptr")]).is_err());
        let bad_pattern = SpacingOverride { pattern: Some("(".into()), ..entry("tei-w") };
        assert!(compile(&[bad_pattern]).is_err());
    }
}
