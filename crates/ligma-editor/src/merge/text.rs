//! Merges two edits of the same text, character styles included.

use super::*;

/// How a character looks where it differs from its layer.
#[derive(Clone, PartialEq, Default)]
struct Style {
    bold: bool,
    italic: bool,
    color: String,
    size: f64,
    family: String,
    weight: u16,
}

type Styled = Vec<(char, Style)>;

/// `base[from.0..from.1]` became `side[to.0..to.1]`, in characters.
#[derive(Clone, Copy)]
struct Hunk {
    from: (usize, usize),
    to: (usize, usize),
}

/// Both edits combined, or `None` if they overlap.
pub(super) fn merge(base: &Node, ours: &Node, theirs: &Node) -> Option<(String, Vec<Span>)> {
    let (b, o, t) = (styled(base), styled(ours), styled(theirs));
    let (our_hunks, their_hunks) = (diff(&b, &o), diff(&b, &t));
    let mut out: Styled = Vec::new();
    let (mut i, mut j, mut at) = (0, 0, 0);
    // Where the next unchanged character of the base is in each copy.
    let (mut in_ours, mut in_theirs) = (0, 0);
    loop {
        let (ours_next, theirs_next) = (our_hunks.get(i), their_hunks.get(j));
        if let (Some(x), Some(y)) = (ours_next, theirs_next) {
            if overlap(x.from, y.from) {
                // Making the same edit twice is no conflict.
                let (a, c) = (&o[x.to.0..x.to.1], &t[y.to.0..y.to.1]);
                if x.from != y.from || a != c {
                    return None;
                }
            }
        }
        let start = [ours_next, theirs_next].iter().flatten().map(|h| h.from.0).min();
        for k in at..start.unwrap_or(b.len()) {
            let (was, x, y) = (&b[k], &o[in_ours + k - at], &t[in_theirs + k - at]);
            let style = if x.1 == was.1 || x.1 == y.1 {
                &y.1
            } else if y.1 == was.1 {
                &x.1
            } else {
                return None;
            };
            out.push((was.0, style.clone()));
        }
        let Some(start) = start else { break };
        let (mine, yours) = (
            ours_next.filter(|h| h.from.0 == start).copied(),
            theirs_next.filter(|h| h.from.0 == start).copied(),
        );
        // Edits that start at the same place are the same edit, see above.
        let same = mine.is_some() && yours.is_some();
        let (hunk, from_ours) = match (mine, yours) {
            (Some(h), None) => (h, true),
            (_, Some(h)) => (h, false),
            _ => break,
        };
        let side = if from_ours { &o } else { &t };
        out.extend_from_slice(&side[hunk.to.0..hunk.to.1]);
        let kept = start - at;
        let removed = hunk.from.1 - hunk.from.0;
        (in_ours, in_theirs) = (in_ours + kept, in_theirs + kept);
        at = hunk.from.1;
        if from_ours || same {
            in_ours = our_hunks[i].to.1;
            i += 1;
        } else {
            in_ours += removed;
        }
        if !from_ours || same {
            in_theirs = their_hunks[j].to.1;
            j += 1;
        } else {
            in_theirs += removed;
        }
    }
    let spans = spans(&out);
    Some((out.into_iter().map(|c| c.0).collect(), spans))
}

fn overlap(a: (usize, usize), b: (usize, usize)) -> bool {
    // Two edits also clash when one inserts right where the other changes.
    if a.0 == a.1 || b.0 == b.1 { a.0 <= b.1 && b.0 <= a.1 } else { a.0 < b.1 && b.0 < a.1 }
}

fn styled(n: &Node) -> Styled {
    let mut out: Styled = n.text.chars().map(|c| (c, Style::default())).collect();
    for s in &n.spans {
        let end = s.start.saturating_add(s.len).min(out.len());
        for c in out.get_mut(s.start..end).into_iter().flatten() {
            c.1 = Style {
                bold: s.bold,
                italic: s.italic,
                color: s.color.clone(),
                size: s.size,
                family: s.family.clone(),
                weight: s.weight,
            };
        }
    }
    out
}

fn spans(chars: &Styled) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let plain = Style::default();
    let mut last = &plain;
    for (i, (_, s)) in chars.iter().enumerate() {
        if s == last && *s != plain {
            out.last_mut().unwrap().len += 1;
        } else if *s != plain {
            out.push(Span {
                start: i,
                len: 1,
                bold: s.bold,
                italic: s.italic,
                color: s.color.clone(),
                size: s.size,
                family: s.family.clone(),
                weight: s.weight,
            });
        }
        last = s;
    }
    out
}

/// Words, and every other character by itself, as character ranges.
fn tokens(chars: &Styled) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, (c, _)) in chars.iter().enumerate() {
        match out.last_mut() {
            Some(last) if c.is_alphanumeric() && chars[i - 1].0.is_alphanumeric() => last.1 = i + 1,
            _ => out.push((i, i + 1)),
        }
    }
    out
}

/// The changed ranges between two texts, word by word.
fn diff(from: &Styled, to: &Styled) -> Vec<Hunk> {
    /// Past this many comparisons, everything between the first and the last
    /// change counts as one change.
    const MAX_CELLS: usize = 4_000_000;

    let (a, b) = (tokens(from), tokens(to));
    let same = |x: &(usize, usize), y: &(usize, usize)| {
        x.1 - x.0 == y.1 - y.0 && from[x.0..x.1].iter().zip(&to[y.0..y.1]).all(|(p, q)| p.0 == q.0)
    };
    let head = a.iter().zip(&b).take_while(|(x, y)| same(x, y)).count();
    let tail =
        a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| same(x, y)).count();
    let (mid_a, mid_b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let (rows, cols) = (mid_a.len(), mid_b.len());

    // Which tokens survive: the longest common subsequence.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    if (rows + 1) * (cols + 1) <= MAX_CELLS {
        let mut best = vec![0_u32; (rows + 1) * (cols + 1)];
        let cell = |i: usize, j: usize| i * (cols + 1) + j;
        for i in (0..rows).rev() {
            for j in (0..cols).rev() {
                best[cell(i, j)] = if same(&mid_a[i], &mid_b[j]) {
                    best[cell(i + 1, j + 1)] + 1
                } else {
                    best[cell(i + 1, j)].max(best[cell(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < rows && j < cols {
            if same(&mid_a[i], &mid_b[j]) {
                pairs.push((i, j));
                (i, j) = (i + 1, j + 1);
            } else if best[cell(i + 1, j)] >= best[cell(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    pairs.push((rows, cols));

    let start = |list: &[(usize, usize)], i: usize, len: usize| list.get(i).map_or(len, |t| t.0);
    let mut hunks = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (p, q) in pairs {
        if p > i || q > j {
            hunks.push(Hunk {
                from: (start(&a, head + i, from.len()), start(&a, head + p, from.len())),
                to: (start(&b, head + j, to.len()), start(&b, head + q, to.len())),
            });
        }
        (i, j) = (p + 1, q + 1);
    }
    hunks
}
