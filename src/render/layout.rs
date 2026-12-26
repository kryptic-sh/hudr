//! Layout: joining segments into lines and fitting them, or a single text, to a
//! width.

use unicode_width::{
    UnicodeWidthChar,
    UnicodeWidthStr,
};

use crate::segments::{
    BuiltSegment,
    StyledRun,
};
use crate::theme::Style;

/// Truncate `text` to at most `max_cols` display columns, appending `…` when
/// truncation occurs. Wide (2-column) characters are dropped whole at the
/// boundary, and zero-width combining marks stay attached to their base char.
pub fn truncate_text_to_width(text: &str, max_cols: usize) -> String {
    if UnicodeWidthStr::width(text) <= max_cols {
        return text.to_string();
    }
    if max_cols == 0 {
        return String::new();
    }
    if max_cols == 1 {
        return "\u{2026}".to_string();
    }

    let budget = max_cols - 1;
    let mut out = String::with_capacity(text.len().min(max_cols * 4));
    let mut used = 0usize;
    let mut has_base = false;

    for ch in text.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if cw == 0 {
            if has_base {
                out.push(ch);
            }
            continue;
        }
        if used + cw > budget {
            break;
        }
        out.push(ch);
        used += cw;
        has_base = true;
    }
    out.push('\u{2026}');
    out
}

fn runs_width(runs: &[StyledRun]) -> usize {
    runs.iter()
        .map(|r| UnicodeWidthStr::width(r.text.as_str()))
        .sum()
}

fn seg_width(seg: &BuiltSegment) -> usize {
    runs_width(&seg.runs)
}

fn join_segments(segs: &[&BuiltSegment], sep: &StyledRun) -> Vec<StyledRun> {
    let mut out = Vec::new();
    for (i, seg) in segs.iter().enumerate() {
        if i > 0 && !sep.text.is_empty() {
            out.push(sep.clone());
        }
        out.extend(seg.runs.iter().cloned());
    }
    out
}

pub(super) fn join_unbounded(
    left: &[BuiltSegment],
    right: &[BuiltSegment],
    sep: &StyledRun,
) -> Vec<StyledRun> {
    let left_refs: Vec<&BuiltSegment> = left.iter().collect();
    let right_refs: Vec<&BuiltSegment> = right.iter().collect();
    let mut out = join_segments(&left_refs, sep);
    if !right_refs.is_empty() {
        if !out.is_empty() {
            out.push(StyledRun {
                text: "  ".to_string(),
                style: Style::default(),
            });
        }
        out.extend(join_segments(&right_refs, sep));
    }
    out
}

/// One side of a truncated line: its segments and, index for index, the
/// narrower form (from [`build_narrow`]) to try before dropping each one.
///
/// [`build_narrow`]: crate::segments::build_narrow
#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    pub(super) segs: &'a [BuiltSegment],
    pub(super) narrow: &'a [Option<BuiltSegment>],
}

/// Which side of a split row a candidate segment belongs to.
///
/// Ordered `Left < Right` so priority ties break rightmost-first (`right`
/// before `left`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SideKind {
    Left,
    Right,
}

fn side_metrics(chosen: &[Option<&BuiltSegment>], sep_w: usize) -> (usize, usize) {
    let mut count = 0usize;
    let mut width = 0usize;
    for seg in chosen.iter().flatten() {
        width += seg_width(seg);
        count += 1;
    }
    if count > 1 {
        width += sep_w * (count - 1);
    }
    (count, width)
}

/// Jointly narrow and drop segments across `left` and `right` by highest
/// priority number first (tie-breaking rightmost-first: `right` before `left`,
/// then higher index) until the row fits `width`.
pub(super) fn layout_truncate_split(
    left: Side<'_>,
    right: Side<'_>,
    width: usize,
    sep: &StyledRun,
) -> Vec<StyledRun> {
    let sep_w = UnicodeWidthStr::width(sep.text.as_str());
    let gap = 2usize;

    let mut left_chosen: Vec<Option<&BuiltSegment>> = left.segs.iter().map(Some).collect();
    let mut right_chosen: Vec<Option<&BuiltSegment>> = right.segs.iter().map(Some).collect();
    let mut left_narrowed = vec![false; left.segs.len()];
    let mut right_narrowed = vec![false; right.segs.len()];

    loop {
        let (left_count, left_w) = side_metrics(&left_chosen, sep_w);
        let (right_count, right_w) = side_metrics(&right_chosen, sep_w);
        let total_count = left_count + right_count;
        if total_count == 0 {
            break;
        }
        let total_w = if left_count > 0 && right_count > 0 {
            left_w + gap + right_w
        } else {
            left_w + right_w
        };
        if total_w <= width {
            break;
        }

        let left_candidates = left_chosen
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.map(|_| (left.segs[i].priority, SideKind::Left, i)));
        let right_candidates = right_chosen
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.map(|_| (right.segs[i].priority, SideKind::Right, i)));
        let Some((_, side_kind, idx)) = left_candidates.chain(right_candidates).max() else {
            break;
        };

        let (chosen, narrowed, narrow_opt) = match side_kind {
            SideKind::Left => (
                &mut left_chosen[idx],
                &mut left_narrowed[idx],
                left.narrow.get(idx).and_then(Option::as_ref),
            ),
            SideKind::Right => (
                &mut right_chosen[idx],
                &mut right_narrowed[idx],
                right.narrow.get(idx).and_then(Option::as_ref),
            ),
        };
        // Narrowing runs even on the last remaining segment; only dropping it
        // is held back so at least one segment survives to be clamped.
        match narrow_opt {
            Some(narrow) if !*narrowed => {
                *chosen = Some(narrow);
                *narrowed = true;
            }
            _ if total_count > 1 => *chosen = None,
            _ => break,
        }
    }

    let left_kept: Vec<&BuiltSegment> = left_chosen.into_iter().flatten().collect();
    let right_kept: Vec<&BuiltSegment> = right_chosen.into_iter().flatten().collect();

    match (left_kept.is_empty(), right_kept.is_empty()) {
        (true, true) => Vec::new(),
        (false, true) => {
            let joined = join_segments(&left_kept, sep);
            truncate_runs_to_width(&joined, width)
        }
        (true, false) => {
            let joined = join_segments(&right_kept, sep);
            truncate_runs_to_width(&joined, width)
        }
        (false, false) => {
            let mut left_runs = join_segments(&left_kept, sep);
            let right_runs = join_segments(&right_kept, sep);
            let left_w = runs_width(&left_runs);
            let right_w = runs_width(&right_runs);
            let pad = width.saturating_sub(left_w + right_w).max(1);
            left_runs.push(StyledRun {
                text: " ".repeat(pad),
                style: Style::default(),
            });
            left_runs.extend(right_runs);
            truncate_runs_to_width(&left_runs, width)
        }
    }
}

pub(super) fn layout_wrap(
    left: &[BuiltSegment],
    right: &[BuiltSegment],
    width: usize,
    sep: &StyledRun,
) -> Vec<Vec<StyledRun>> {
    let sep_w = UnicodeWidthStr::width(sep.text.as_str());
    let mut lines: Vec<Vec<StyledRun>> = Vec::new();
    let mut cur: Vec<StyledRun> = Vec::new();
    let mut cur_w = 0usize;

    for seg in left.iter().chain(right.iter()) {
        let w = seg_width(seg);
        let needed = if cur.is_empty() { w } else { sep_w + w };
        if !cur.is_empty() && cur_w + needed > width {
            lines.push(cur);
            cur = Vec::new();
            cur_w = 0;
        }
        if !cur.is_empty() && !sep.text.is_empty() {
            cur.push(sep.clone());
            cur_w += sep_w;
        }
        if w > width {
            let clamped = truncate_runs_to_width(&seg.runs, width);
            cur_w += runs_width(&clamped);
            cur.extend(clamped);
        } else {
            cur.extend(seg.runs.iter().cloned());
            cur_w += w;
        }
    }

    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

pub fn truncate_runs_to_width(runs: &[StyledRun], max_cols: usize) -> Vec<StyledRun> {
    if runs_width(runs) <= max_cols {
        return runs.to_vec();
    }
    if max_cols == 0 {
        return Vec::new();
    }
    if max_cols == 1 {
        let style = runs.first().map(|r| r.style).unwrap_or_default();
        return vec![StyledRun {
            text: "\u{2026}".to_string(),
            style,
        }];
    }

    let budget = max_cols - 1;
    let mut out: Vec<StyledRun> = Vec::new();
    let mut used = 0usize;
    let mut has_base = false;
    let mut last_style = Style::default();

    'outer: for run in runs {
        let mut piece = String::new();
        for ch in run.text.chars() {
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if cw == 0 {
                if has_base {
                    piece.push(ch);
                }
                continue;
            }
            if used + cw > budget {
                if !piece.is_empty() {
                    out.push(StyledRun {
                        text: piece,
                        style: run.style,
                    });
                }
                last_style = run.style;
                break 'outer;
            }
            piece.push(ch);
            used += cw;
            has_base = true;
            last_style = run.style;
        }
        if !piece.is_empty() {
            out.push(StyledRun {
                text: piece,
                style: run.style,
            });
        }
    }

    if let Some(last) = out.last_mut() {
        last.text.push('\u{2026}');
    } else {
        out.push(StyledRun {
            text: "\u{2026}".to_string(),
            style: last_style,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combining_marks_are_not_orphaned_when_clamped() {
        assert_eq!(truncate_text_to_width("e\u{0301}abc", 2), "e\u{0301}…");
        assert_eq!(truncate_text_to_width("\u{0301}abc", 2), "a…");
        assert_eq!(truncate_text_to_width("日本語", 3), "日…");
        assert_eq!(truncate_text_to_width("日本語", 2), "…");
        assert_eq!(truncate_text_to_width("日本語", 0), "");
    }
}
