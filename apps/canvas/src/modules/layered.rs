//! Lays out connected boxes in ranks, so that links mostly point one way and rarely cross.

/// The way links flow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flow {
    Right,
    Down,
}

/// Room kept free where a link passes a rank on its way to a later one.
const LANE: f32 = 26.0;

/// Returns the centre of every box. `edges` hold indices into `sizes`.
pub fn layout(sizes: &[[f32; 2]], edges: &[(usize, usize)], flow: Flow, gap: [f32; 2]) -> Vec<[f32; 2]> {
    let boxes = sizes.len();
    let mut ranks = rank(boxes, edges);
    // A link that skips ranks gets an invisible box in each of them, so that it does not run behind a visible one.
    let (mut sizes, mut steps) = (sizes.to_vec(), Vec::new());
    for &(a, b) in edges {
        let (first, last) = if ranks[a] <= ranks[b] { (a, b) } else { (b, a) };
        let mut from = first;
        for rank in ranks[first] + 1..ranks[last] {
            sizes.push(if flow == Flow::Right { [0.0, LANE] } else { [LANE, 0.0] });
            ranks.push(rank);
            steps.push((from, sizes.len() - 1));
            from = sizes.len() - 1;
        }
        steps.push((from, last));
    }
    let mut centers = place(&sizes, &steps, &ranks, flow, gap);
    centers.truncate(boxes);
    centers
}

/// Folds a layout that is too long into lines that run to and fro, so that the next step is never far away. The lines are
/// rows if the flow is to the right and columns if it is down. A line takes as many ranks as fit in `length`, so a chain
/// that grows keeps its lines. `gap` is the room between ranks, between boxes in a rank, and between lines.
/// Returns nothing if everything fits in one line.
pub fn fold(
    sizes: &[[f32; 2]],
    edges: &[(usize, usize)],
    flow: Flow,
    length: f32,
    gap: [f32; 3],
) -> Option<Vec<[f32; 2]>> {
    let (along, across) = if flow == Flow::Right { (0, 1) } else { (1, 0) };
    let ranks = rank(sizes.len(), edges);
    let longest = sizes.iter().map(|s| s[along]).fold(0.0, f32::max);
    let places = ((length + gap[0]) / (longest + gap[0])) as usize;
    let count = ranks.iter().max().map_or(0, |r| r + 1);
    if places < 2 || count <= places {
        return None;
    }
    // Links that skip ranks may cross lines, so they get no lane and no say.
    let near: Vec<_> = edges.iter().copied().filter(|&(a, b)| ranks[a].abs_diff(ranks[b]) == 1).collect();
    let mut centers = place(sizes, &near, &ranks, flow, [gap[0], gap[1]]);
    let mut start = 0.0;
    for line in 0..count.div_ceil(places) {
        let boxes: Vec<usize> = (0..sizes.len()).filter(|&n| ranks[n] / places == line).collect();
        let first = boxes.iter().map(|&n| centers[n][across] - sizes[n][across] / 2.0).fold(f32::MAX, f32::min);
        let last = boxes.iter().map(|&n| centers[n][across] + sizes[n][across] / 2.0).fold(f32::MIN, f32::max);
        for node in boxes {
            let step = ranks[node] % places;
            let place = if line % 2 == 0 { step } else { places - 1 - step };
            centers[node][along] = place as f32 * (longest + gap[0]) + longest / 2.0;
            centers[node][across] += start - first;
        }
        start += last - first + gap[2];
    }
    Some(centers)
}

fn place(sizes: &[[f32; 2]], edges: &[(usize, usize)], ranks: &[usize], flow: Flow, gap: [f32; 2]) -> Vec<[f32; 2]> {
    // Work as if the flow were rightwards; `along` is the direction of flow and `across` is the other one.
    let (along, across) = if flow == Flow::Right { (0, 1) } else { (1, 0) };
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); ranks.iter().max().map_or(0, |r| r + 1)];
    for (node, &rank) in ranks.iter().enumerate() {
        columns[rank].push(node);
    }
    uncross(&mut columns, edges);

    let mut centers = vec![[0.0; 2]; sizes.len()];
    let mut start = 0.0;
    for column in &columns {
        let depth = column.iter().map(|&n| sizes[n][along]).fold(0.0, f32::max);
        for &node in column {
            centers[node][along] = start + depth / 2.0;
        }
        start += depth + gap[0];
    }
    // Pull each node towards the middle of its neighbours, then push overlapping ones apart, forwards and back.
    for column in &columns {
        spread(column, sizes, &mut centers, across, gap[1]);
    }
    let order: Vec<usize> = (0..columns.len()).chain((0..columns.len()).rev()).collect();
    for &column in order.iter().cycle().take(order.len() * 3) {
        for &node in &columns[column] {
            // Lanes pull harder than boxes, which keeps the links in them straight.
            let weight = |n: usize| if sizes[n][along] == 0.0 || sizes[node][along] == 0.0 { 8.0 } else { 1.0 };
            let near = neighbours(node, edges).filter(|&n| ranks[n] != column).map(|n| (centers[n][across], weight(n)));
            let (sum, weights) = near.fold((0.0, 0.0), |(sum, weights), (at, w)| (sum + at * w, weights + w));
            if weights > 0.0 {
                centers[node][across] = sum / weights;
            }
        }
        spread(&columns[column], sizes, &mut centers, across, gap[1]);
    }
    centers
}

fn neighbours(node: usize, edges: &[(usize, usize)]) -> impl Iterator<Item = usize> {
    edges.iter().filter_map(move |&(a, b)| {
        if a == node {
            Some(b)
        } else if b == node {
            Some(a)
        } else {
            None
        }
    })
}

/// Longest path from a source, ignoring the links that would close a circle.
fn rank(count: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut forward: Vec<(usize, usize)> = Vec::new();
    for &(a, b) in edges {
        if a != b && !reaches(b, a, &forward) {
            forward.push((a, b));
        }
    }
    let mut ranks = vec![0; count];
    for _ in 0..count {
        let mut settled = true;
        for &(a, b) in &forward {
            if ranks[b] <= ranks[a] {
                ranks[b] = ranks[a] + 1;
                settled = false;
            }
        }
        if settled {
            break;
        }
    }
    ranks
}

fn reaches(from: usize, to: usize, edges: &[(usize, usize)]) -> bool {
    let (mut seen, mut stack) = (vec![from], vec![from]);
    while let Some(node) = stack.pop() {
        if node == to {
            return true;
        }
        for &(a, b) in edges {
            if a == node && !seen.contains(&b) {
                seen.push(b);
                stack.push(b);
            }
        }
    }
    false
}

/// Orders each column by the average position of its neighbours in the column before it, then after it.
fn uncross(columns: &mut [Vec<usize>], edges: &[(usize, usize)]) {
    for sweep in 0..6 {
        for i in 1..columns.len() {
            let (column, fixed) = if sweep % 2 == 0 { (i, i - 1) } else { (columns.len() - 1 - i, columns.len() - i) };
            let reference = columns[fixed].clone();
            let mut keyed: Vec<(f32, usize)> = columns[column]
                .iter()
                .enumerate()
                .map(|(place, &node)| {
                    let near: Vec<usize> =
                        neighbours(node, edges).filter_map(|n| reference.iter().position(|&r| r == n)).collect();
                    let key = if near.is_empty() {
                        place as f32
                    } else {
                        near.iter().sum::<usize>() as f32 / near.len() as f32
                    };
                    (key, node)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            columns[column] = keyed.into_iter().map(|(_, node)| node).collect();
        }
    }
}

/// Keeps the order of a column and moves its nodes apart, leaving their common centre where it was.
fn spread(column: &[usize], sizes: &[[f32; 2]], centers: &mut [[f32; 2]], across: usize, gap: f32) {
    let wanted: f32 = column.iter().map(|&n| centers[n][across]).sum();
    for pair in column.windows(2) {
        let least = centers[pair[0]][across] + (sizes[pair[0]][across] + sizes[pair[1]][across]) / 2.0 + gap;
        centers[pair[1]][across] = centers[pair[1]][across].max(least);
    }
    let shift = (wanted - column.iter().map(|&n| centers[n][across]).sum::<f32>()) / column.len().max(1) as f32;
    column.iter().for_each(|&n| centers[n][across] += shift);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Rect;

    const SIZE: [f32; 2] = [200.0, 100.0];

    fn boxes(count: usize, edges: &[(usize, usize)], flow: Flow) -> Vec<Rect> {
        let sizes = vec![SIZE; count];
        layout(&sizes, edges, flow, [80.0, 30.0]).into_iter().map(|c| Rect::centered(c, SIZE)).collect()
    }

    fn assert_apart(boxes: &[Rect]) {
        for (i, a) in boxes.iter().enumerate() {
            assert!(boxes[i + 1..].iter().all(|b| !a.overlaps(b)), "box {i} overlaps another");
        }
    }

    #[test]
    fn links_point_along_the_flow() {
        let edges = [(0, 1), (0, 2), (1, 3), (2, 3)];
        let right = boxes(4, &edges, Flow::Right);
        assert!(edges.iter().all(|&(a, b)| right[a].right() < right[b].x));
        assert_apart(&right);
        let down = boxes(4, &edges, Flow::Down);
        assert!(edges.iter().all(|&(a, b)| down[a].bottom() < down[b].y));
        assert_apart(&down);
    }

    #[test]
    fn a_link_that_skips_a_rank_has_a_free_way() {
        // 0-1-2, and 0-2 passes the rank of 1.
        let placed = boxes(3, &[(0, 1), (1, 2), (0, 2)], Flow::Right);
        let halfway = (placed[0].center()[1] + placed[2].center()[1]) / 2.0;
        assert!(halfway < placed[1].y || halfway > placed[1].bottom(), "{placed:?}");
    }

    #[test]
    fn a_long_chain_folds_to_and_fro_and_keeps_its_lines_as_it_grows() {
        let fold = |count: usize| {
            let edges: Vec<_> = (1..count).map(|n| (n - 1, n)).collect();
            super::fold(&vec![SIZE; count], &edges, Flow::Right, 800.0, [80.0, 30.0, 60.0])
        };
        assert_eq!(fold(3), None);
        let placed = fold(8).unwrap();
        // Three in a row, then straight down, then back.
        assert_eq!(placed[2][0], placed[3][0]);
        assert_eq!(placed[0][0], placed[5][0]);
        assert!(placed[4][0] < placed[3][0] && placed[6][1] > placed[5][1] && placed[7][0] > placed[6][0]);
        assert_eq!(fold(9).unwrap()[..8], placed[..]);
        // A branch and a link back to the start do not stop it.
        let edges = [(0, 1), (1, 2), (2, 3), (3, 4), (1, 5), (4, 0)];
        let placed = super::fold(&[SIZE; 6], &edges, Flow::Right, 800.0, [80.0, 30.0, 60.0]).unwrap();
        assert!(placed[3][1] > placed[2][1] && placed[4][0] < placed[3][0]);
        assert_apart(&placed.into_iter().map(|c| Rect::centered(c, SIZE)).collect::<Vec<_>>());
    }

    #[test]
    fn a_circle_still_gets_a_layout() {
        assert_apart(&boxes(3, &[(0, 1), (1, 2), (2, 0), (1, 1)], Flow::Right));
    }

    #[test]
    fn crossed_links_are_untangled() {
        // Without reordering, 0-3 and 1-2 cross.
        let placed = boxes(4, &[(0, 3), (1, 2)], Flow::Right);
        assert_eq!(placed[0].y < placed[1].y, placed[3].y < placed[2].y);
    }

    #[test]
    fn a_parent_sits_in_the_middle_of_its_children() {
        let placed = boxes(4, &[(0, 1), (0, 2), (0, 3)], Flow::Right);
        assert!((placed[0].y - placed[2].y).abs() < 1.0);
    }

    #[test]
    fn nothing_is_fine() {
        assert!(boxes(0, &[], Flow::Right).is_empty());
    }
}
