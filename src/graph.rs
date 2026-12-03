//! Follows the diagram's connections.

use crate::svg::Diagram;
use std::collections::{BTreeSet, HashMap, VecDeque};

pub type Lit = (BTreeSet<usize>, BTreeSet<usize>);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Up,
    Down,
}

/// The boxes and lines that can be reached.
pub fn reach(d: &Diagram, start: usize, way: Way) -> Lit {
    let (mut nodes, mut edges, mut todo) = (BTreeSet::from([start]), BTreeSet::new(), vec![start]);
    while let Some(at) = todo.pop() {
        for (n, e) in d.edges.iter().enumerate() {
            let (a, b) = if way == Way::Down { (e.from, e.to) } else { (e.to, e.from) };
            if a == at {
                edges.insert(n);
                if nodes.insert(b) {
                    todo.push(b);
                }
            }
        }
    }
    (nodes, edges)
}

/// The boxes and lines directly connected.
pub fn near(d: &Diagram, at: usize) -> Lit {
    let edges: BTreeSet<usize> = d.edges.iter().enumerate().filter(|(_, e)| e.from == at || e.to == at).map(|(n, _)| n).collect();
    let nodes = edges.iter().flat_map(|&n| [d.edges[n].from, d.edges[n].to]).chain([at]).collect();
    (nodes, edges)
}

/// Only the lines between them.
pub fn among(d: &Diagram, nodes: &[usize]) -> Lit {
    let nodes: BTreeSet<usize> = nodes.iter().copied().collect();
    let edges = d.edges.iter().enumerate().filter(|(_, e)| nodes.contains(&e.from) && nodes.contains(&e.to)).map(|(n, _)| n).collect();
    (nodes, edges)
}

/// The boxes and lines of the shortest path (in order).
pub fn route(d: &Diagram, a: usize, b: usize) -> Option<(Vec<usize>, Vec<usize>)> {
    let mut came: HashMap<usize, Option<(usize, usize)>> = HashMap::from([(a, None)]);
    let mut todo = VecDeque::from([a]);
    while let Some(at) = todo.pop_front() {
        for (n, e) in d.edges.iter().enumerate() {
            if e.from == at && !came.contains_key(&e.to) {
                came.insert(e.to, Some((at, n)));
                todo.push_back(e.to);
            }
        }
    }
    let (mut nodes, mut edges, mut at) = (vec![b], vec![], b);
    while let Some((before, n)) = *came.get(&at)? {
        nodes.push(before);
        edges.push(n);
        at = before;
    }
    nodes.reverse();
    edges.reverse();
    Some((nodes, edges))
}

/// The nearest box in that direction.
pub fn toward(d: &Diagram, at: usize, dx: f64, dy: f64) -> usize {
    let mid = |r: [f64; 4]| (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    let (x, y) = mid(d.nodes[at].rect);
    (0..d.nodes.len())
        .filter(|&n| n != at)
        .filter_map(|n| {
            let (a, b) = mid(d.nodes[n].rect);
            let (along, off) = ((a - x) * dx + (b - y) * dy, ((a - x) * dy).abs() + ((b - y) * dx).abs());
            (along > 1.0).then_some((along + 2.5 * off, n))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(at, |(_, n)| n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::tests::three;

    #[test]
    fn what_is_up_and_down_and_between() {
        let d = three(); // a→b, b→c, b→a
        assert_eq!(route(&d, 0, 2), Some((vec![0, 1, 2], vec![0, 1])));
        assert_eq!(route(&d, 2, 0), None);
        assert_eq!(route(&d, 0, 0), Some((vec![0], vec![])));
        assert_eq!(reach(&d, 2, Way::Up), (BTreeSet::from([0, 1, 2]), BTreeSet::from([0, 1, 2])));
        assert_eq!(reach(&d, 2, Way::Down), (BTreeSet::from([2]), BTreeSet::new()));
        assert_eq!(near(&d, 2), (BTreeSet::from([1, 2]), BTreeSet::from([1])));
        assert_eq!(among(&d, &[0, 1]).1, BTreeSet::from([0, 2]));
    }

    #[test]
    fn arrows_go_to_the_box_there() {
        let d = three();
        assert_eq!([toward(&d, 0, 1.0, 0.0), toward(&d, 1, -1.0, 0.0), toward(&d, 0, -1.0, 0.0), toward(&d, 1, 0.0, 1.0)], [1, 0, 0, 2]);
    }
}
