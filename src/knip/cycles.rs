//! Finds files that import each other.

use std::collections::{HashSet, VecDeque};

/// Finds the shortest cycle through each import. `successors` has the files that
/// each file imports, in order. A cycle starts at its first file.
pub fn find(successors: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let components = components(successors);
    let mut cycles = Vec::new();
    let mut seen = HashSet::new();
    let mut previous = vec![usize::MAX; successors.len()];
    for source in 0..successors.len() {
        if successors[source].contains(&source) {
            cycles.push(vec![source]);
        }
        let is_near = |file: &usize| components[*file] == components[source] && *file != source;
        let mut reached = HashSet::from([source]);
        let mut queue = VecDeque::from([source]);
        while let Some(file) = queue.pop_front() {
            for next in successors[file].iter().copied().filter(is_near) {
                if !reached.insert(next) {
                    continue;
                }
                previous[next] = file;
                queue.push_back(next);
                if !successors[next].contains(&source) {
                    continue;
                }
                let steps = std::iter::successors(Some(next), |file| {
                    (*file != source).then(|| previous[*file])
                });
                let mut cycle: Vec<usize> = steps.collect();
                cycle.reverse();
                let first = (0..cycle.len()).min_by_key(|index| cycle[*index]);
                cycle.rotate_left(first.unwrap_or_default());
                if seen.insert(cycle.clone()) {
                    cycles.push(cycle);
                }
            }
        }
    }
    cycles
}

/// Numbers the files so that those with the same number reach each other
/// (Tarjan's algorithm, without recursion).
fn components(successors: &[Vec<usize>]) -> Vec<usize> {
    const NONE: usize = usize::MAX;
    let count = successors.len();
    let (mut order, mut low) = (vec![NONE; count], vec![NONE; count]);
    let mut component = vec![NONE; count];
    let mut stack = Vec::new();
    let mut visited = 0;
    for root in 0..count {
        if order[root] != NONE {
            continue;
        }
        let mut path = vec![(root, 0)];
        while let Some((file, step)) = path.last_mut() {
            let file = *file;
            if *step == 0 && order[file] == NONE {
                (order[file], low[file]) = (visited, visited);
                visited += 1;
                stack.push(file);
            }
            if let Some(next) = successors[file].get(*step) {
                *step += 1;
                if order[*next] == NONE {
                    path.push((*next, 0));
                } else if component[*next] == NONE {
                    low[file] = low[file].min(order[*next]);
                }
                continue;
            }
            path.pop();
            if let Some((caller, _)) = path.last() {
                low[*caller] = low[*caller].min(low[file]);
            }
            if low[file] == order[file] {
                while let Some(member) = stack.pop() {
                    component[member] = file;
                    if member == file {
                        break;
                    }
                }
            }
        }
    }
    component
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_shortest_cycles() {
        // 0 -> 1 -> 2 -> 0, 1 -> 0, 3 -> 3, 4 -> 0
        let files = [vec![1], vec![0, 2], vec![0], vec![3], vec![0]];
        let mut found = find(&files);
        found.sort();
        assert_eq!(found, [vec![0, 1], vec![0, 1, 2], vec![3]]);
    }
}
