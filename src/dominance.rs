//! Cooper, Harvey and Kennedy's iterative immediate dominators. Traverse
//! without recursion, then index the dominator tree by preorder intervals.
pub(crate) struct Dominance {
    enter: Vec<usize>,
    end: Vec<usize>,
}
impl Dominance {
    pub fn compute(edges: &[Vec<usize>], preds: &[Vec<usize>]) -> Option<Self> {
        let n = edges.len();
        let mut seen = vec![false; n];
        let mut order = Vec::with_capacity(n);
        let mut work = vec![(0, false)];
        while let Some((b, finished)) = work.pop() {
            if finished {
                order.push(b)
            } else if !seen[b] {
                seen[b] = true;
                work.push((b, true));
                work.extend(edges[b].iter().map(|&s| (s, false)));
            }
        }
        if order.len() != n {
            return None;
        }
        order.reverse();
        let mut rank = vec![0; n];
        for (r, &b) in order.iter().enumerate() {
            rank[b] = r
        }
        let mut parent = vec![usize::MAX; n];
        parent[0] = 0;
        loop {
            let mut changed = false;
            for &b in &order[1..] {
                let mut incoming = preds[b]
                    .iter()
                    .copied()
                    .filter(|&p| parent[p] != usize::MAX);
                let mut dom = incoming.next()?;
                for mut other in incoming {
                    while other != dom {
                        if rank[other] > rank[dom] {
                            other = parent[other]
                        } else {
                            dom = parent[dom]
                        }
                    }
                }
                if parent[b] != dom {
                    parent[b] = dom;
                    changed = true
                }
            }
            if !changed {
                break;
            }
        }
        let mut children = vec![vec![]; n];
        for (child, &p) in parent.iter().enumerate().skip(1) {
            children[p].push(child)
        }
        let mut enter = vec![0; n];
        let mut end = vec![0; n];
        let mut clock = 0;
        work.push((0, false));
        while let Some((b, finished)) = work.pop() {
            if finished {
                end[b] = clock
            } else {
                enter[b] = clock;
                clock += 1;
                work.push((b, true));
                work.extend(children[b].iter().map(|&s| (s, false)));
            }
        }
        Some(Self { enter, end })
    }
    pub fn dominates(&self, a: usize, b: usize) -> bool {
        self.enter[a] <= self.enter[b] && self.enter[b] < self.end[a]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_every_four_node_graph_with_entry_without_predecessors() {
        for bits in 0u32..(1 << 12) {
            let mut edges = vec![vec![]; 4];
            let mut preds = vec![vec![]; 4];
            for (src, outs) in edges.iter_mut().enumerate() {
                for (dst, ins) in preds.iter_mut().enumerate().skip(1) {
                    if bits & (1 << (3 * src + dst - 1)) != 0 {
                        outs.push(dst);
                        ins.push(src)
                    }
                }
            }
            let reached = |avoid| {
                let mut seen = [false; 4];
                let mut stack = vec![0usize];
                while let Some(v) = stack.pop() {
                    if v != avoid && !seen[v] {
                        seen[v] = true;
                        stack.extend(&edges[v])
                    }
                }
                seen
            };
            let result = Dominance::compute(&edges, &preds);
            assert_eq!(result.is_some(), reached(4) == [true; 4]);
            if let Some(d) = result {
                for a in 0..4 {
                    for (b, seen) in reached(a).into_iter().enumerate() {
                        assert_eq!(d.dominates(a, b), !seen)
                    }
                }
            }
        }
    }
}
