//! integer dinic maximum flow with checked capacities

use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowError {
    Overflow,
    BadVertex,
}

#[derive(Debug, Clone)]
struct Arc {
    to: u32,
    residual: u64,
}

/// arc 2k is the k-th added arc and 2k + 1 is its reverse
#[derive(Debug, Clone)]
pub struct FlowNet {
    arcs: Vec<Arc>,
    adj: Vec<Vec<u32>>,
    caps: Vec<u64>,
    ends: Vec<(u32, u32)>,
}

/// larger than any usable capacity
/// small enough that sums of arcs into a vertex stay checked
pub const INFINITE: u64 = u64::MAX / 4;

impl FlowNet {
    pub fn new(vertices: usize) -> Self {
        Self { arcs: vec![], adj: vec![vec![]; vertices], caps: vec![], ends: vec![] }
    }
    pub fn vertices(&self) -> usize {
        self.adj.len()
    }
    pub fn arc_count(&self) -> usize {
        self.caps.len()
    }
    pub fn add(&mut self, from: usize, to: usize, cap: u64) -> Result<usize, FlowError> {
        if from >= self.adj.len() || to >= self.adj.len() {
            return Err(FlowError::BadVertex);
        }
        if cap > INFINITE {
            return Err(FlowError::Overflow);
        }
        let k = self.caps.len();
        self.adj[from].push(2 * k as u32);
        self.adj[to].push(2 * k as u32 + 1);
        self.arcs.push(Arc { to: to as u32, residual: cap });
        self.arcs.push(Arc { to: from as u32, residual: 0 });
        self.caps.push(cap);
        self.ends.push((from as u32, to as u32));
        Ok(k)
    }
    pub fn flow_on(&self, k: usize) -> u64 {
        self.arcs[2 * k + 1].residual
    }
    pub fn capacity(&self, k: usize) -> u64 {
        self.caps[k]
    }
    pub fn ends(&self, k: usize) -> (usize, usize) {
        (self.ends[k].0 as usize, self.ends[k].1 as usize)
    }

    pub fn max_flow(&mut self, s: usize, t: usize) -> Result<u64, FlowError> {
        let mut total = 0u64;
        if s == t {
            return Ok(0);
        }
        loop {
            let level = self.levels(s);
            if level[t] == u32::MAX {
                return Ok(total);
            }
            let mut it = vec![0usize; self.adj.len()];
            while let Some(f) = self.augment(s, t, &level, &mut it) {
                total = total.checked_add(f).ok_or(FlowError::Overflow)?;
            }
        }
    }

    fn levels(&self, s: usize) -> Vec<u32> {
        let mut level = vec![u32::MAX; self.adj.len()];
        level[s] = 0;
        let mut q = VecDeque::from([s]);
        while let Some(u) = q.pop_front() {
            for &a in &self.adj[u] {
                let arc = &self.arcs[a as usize];
                if arc.residual > 0 && level[arc.to as usize] == u32::MAX {
                    level[arc.to as usize] = level[u] + 1;
                    q.push_back(arc.to as usize);
                }
            }
        }
        level
    }

    /// one blocking-flow path
    /// iterative so deep time expansions cannot overflow the stack
    fn augment(&mut self, s: usize, t: usize, level: &[u32], it: &mut [usize]) -> Option<u64> {
        let mut path: Vec<u32> = vec![];
        let mut u = s;
        loop {
            if u == t {
                let f = path.iter().map(|&a| self.arcs[a as usize].residual).min()?;
                for &a in &path {
                    self.arcs[a as usize].residual -= f;
                    self.arcs[a as usize ^ 1].residual += f;
                }
                return Some(f);
            }
            let mut advanced = false;
            while it[u] < self.adj[u].len() {
                let a = self.adj[u][it[u]];
                let v = self.arcs[a as usize].to as usize;
                if self.arcs[a as usize].residual > 0 && level[v] == level[u] + 1 {
                    path.push(a);
                    u = v;
                    advanced = true;
                    break;
                }
                it[u] += 1;
            }
            if !advanced {
                let a = path.pop()?;
                u = self.arcs[a as usize ^ 1].to as usize;
                it[u] += 1;
            }
        }
    }

    pub fn source_side(&self, s: usize) -> Vec<bool> {
        self.levels(s).into_iter().map(|l| l != u32::MAX).collect()
    }
}
