//! Equal spacing: finds where a dragged box sits as far from its neighbours
//! as other boxes in its row or column sit from each other.
//!
//! Everything here works along x. For a column, pass boxes through [`flip`].

/// A box as (left, top, right, bottom).
pub type Rect = (f64, f64, f64, f64);

/// Gaps closer than this are equal, and gaps smaller than this don't count.
const EPS: f64 = 0.01;

/// The empty space between two neighbouring boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub from: f64,
    pub to: f64,
    /// Where both neighbours overlap across the row.
    pub lo: f64,
    pub hi: f64,
}

impl Gap {
    fn size(&self) -> f64 {
        self.to - self.from
    }
}

/// Swaps the axes, so that a column reads as a row.
pub fn flip(r: Rect) -> Rect {
    (r.1, r.0, r.3, r.2)
}

fn overlap(a: Rect, b: Rect) -> Option<(f64, f64)> {
    let (lo, hi) = (a.1.max(b.1), a.3.min(b.3));
    (hi - lo > EPS).then_some((lo, hi))
}

/// The boxes level with `moving`.
fn row(moving: Rect, others: &[Rect]) -> Vec<Rect> {
    others.iter().copied().filter(|&o| overlap(moving, o).is_some()).collect()
}

/// The gaps between direct neighbours. A box that overlaps others, such as a
/// background, has no gap to them and doesn't hide the gaps between them.
fn gaps(boxes: &[Rect]) -> Vec<Gap> {
    let mut starts = boxes.to_vec();
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ends = boxes.to_vec();
    ends.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut found: Vec<Gap> = Vec::new();
    for &a in &ends {
        let next = starts.partition_point(|b| b.0 < a.2 + EPS);
        let Some(first) = starts.get(next) else { break };
        // Something else ends in between, so `a` is not the nearest.
        let last = ends.partition_point(|b| b.2 <= first.0);
        if last > 0 && ends[last - 1].2 > a.2 + EPS {
            continue;
        }
        let pair = starts[next..]
            .iter()
            .take_while(|b| b.0 < first.0 + EPS)
            .find_map(|&b| overlap(a, b));
        let Some((lo, hi)) = pair else { continue };
        if !found.iter().any(|g| (g.from - a.2).abs() < EPS) {
            found.push(Gap { from: a.2, to: first.0, lo, hi });
        }
    }
    found
}

/// The gaps beside `moving` that equal another gap in its row, together with
/// the gaps they equal. Empty when the spacing isn't equal.
pub fn equal_gaps(moving: Rect, others: &[Rect]) -> Vec<Gap> {
    let mut boxes = row(moving, others);
    boxes.push(moving);
    let all = gaps(&boxes);
    let same = |a: &Gap, b: &Gap| (a.size() - b.size()).abs() < EPS;
    let beside: Vec<Gap> = all
        .iter()
        .copied()
        .filter(|g| (g.to - moving.0).abs() < EPS || (g.from - moving.2).abs() < EPS)
        .filter(|g| all.iter().filter(|o| same(g, o)).count() > 1)
        .collect();
    all.into_iter().filter(|g| beside.iter().any(|b| same(g, b))).collect()
}

/// The smallest move, under `threshold`, that spaces `moving` equally:
/// halfway between its neighbours, or as far from one of them as two other
/// boxes in the row are apart.
pub fn snap(moving: Rect, others: &[Rect], threshold: f64) -> Option<f64> {
    let row = row(moving, others);
    let width = moving.2 - moving.0;
    let left = row.iter().map(|b| b.2).filter(|&v| v < moving.0 + threshold).max_by(f64::total_cmp);
    let right = row.iter().map(|b| b.0).filter(|&v| v > moving.2 - threshold).min_by(f64::total_cmp);
    let mut moves = Vec::new();
    if let (Some(l), Some(r)) = (left, right) {
        moves.push((l + r - width) / 2.0 - moving.0);
    }
    for gap in gaps(&row) {
        moves.extend(left.map(|l| l + gap.size() - moving.0));
        moves.extend(right.map(|r| r - gap.size() - moving.2));
    }
    moves.retain(|d| d.abs() < threshold);
    moves.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
    moves.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    moves.into_iter().find(|d| {
        !equal_gaps((moving.0 + d, moving.1, moving.2 + d, moving.3), others).is_empty()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, w: f64) -> Rect {
        (x, 0.0, x + w, 100.0)
    }

    #[test]
    fn continues_a_row_on_either_side() {
        let row = [at(100.0, 50.0), at(180.0, 40.0)];
        assert_eq!(snap(at(253.0, 60.0), &row, 6.0), Some(-3.0));
        assert_eq!(snap(at(8.0, 60.0), &row, 6.0), Some(2.0));
        assert_eq!(snap(at(270.0, 60.0), &row, 6.0), None);
        assert_eq!(equal_gaps(at(250.0, 60.0), &row).len(), 2);
    }

    #[test]
    fn centers_between_two_boxes() {
        let row = [at(0.0, 100.0), at(300.0, 100.0)];
        assert_eq!(snap(at(173.0, 50.0), &row, 6.0), Some(2.0));
        assert_eq!(snap(at(120.0, 250.0), &row, 6.0), None);
    }

    #[test]
    fn repeats_a_gap_from_further_along_the_row() {
        let row = [at(0.0, 10.0), at(30.0, 10.0), at(100.0, 10.0)];
        assert_eq!(snap(at(131.0, 10.0), &row, 6.0), Some(-1.0));
        assert_eq!(equal_gaps(at(130.0, 10.0), &row).len(), 2);
    }

    #[test]
    fn ignores_boxes_outside_the_row_and_backgrounds() {
        let below = (180.0, 200.0, 220.0, 300.0);
        assert_eq!(snap(at(253.0, 60.0), &[at(100.0, 50.0), below], 6.0), None);
        let row = [at(-50.0, 900.0), at(100.0, 50.0), at(180.0, 40.0)];
        assert_eq!(snap(at(253.0, 60.0), &row, 6.0), Some(-3.0));
    }

    #[test]
    fn touching_boxes_are_not_spaced() {
        let row = [at(0.0, 100.0), at(100.0, 100.0)];
        assert_eq!(snap(at(203.0, 50.0), &row, 6.0), None);
    }

    #[test]
    fn stacked_boxes_count_as_one_gap() {
        let row = [(0.0, 0.0, 50.0, 40.0), (0.0, 60.0, 50.0, 100.0), at(80.0, 40.0)];
        assert_eq!(equal_gaps(at(150.0, 20.0), &row).len(), 2);
    }
}
