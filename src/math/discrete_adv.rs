//! Discrete & Advanced Mathematics: Combinatorics, Set & Category Axioms,
//! Graph Theory (BFS/DFS/Dijkstra/Bellman-Ford/Kruskal/Topo/Tarjan SCC/Bipartite),
//! Optimization (Golden-section, Gradient Descent, Adam, Simplex LP with Bland's rule),
//! Game Theory (2x2 pure & mixed Nash equilibria), Chaos & Fractals (Logistic Lyapunov,
//! Mandelbrot escape, Lorenz RK4 attractor).

use crate::math::calculus::rk4_integrate;
use crate::math::{MathError, MathResult};
use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap, VecDeque};

// ───────────────────────────── Combinatorics ─────────────────────────────

pub fn factorial_u128(n: u32) -> MathResult<u128> {
    if n > 34 {
        return Err(MathError::new("factorial overflow (>34!) for u128"));
    }
    let mut acc = 1u128;
    for k in 2..=n as u128 {
        acc *= k;
    }
    Ok(acc)
}

pub fn n_choose_r(n: u64, r: u64) -> MathResult<u128> {
    if r > n {
        return Ok(0);
    }
    let k = r.min(n - r);
    let mut acc = 1u128;
    for i in 0..k {
        let num = (n - i) as u128;
        let den = (i + 1) as u128;
        // Reduce numerator/denominator by gcd before multiplying to delay overflow.
        let g = crate::math::foundational::gcd_i128(num as i128, den as i128) as u128;
        let acc_g = crate::math::foundational::gcd_i128(acc as i128, (den / g) as i128) as u128;
        acc = (acc / acc_g)
            .checked_mul(num / g)
            .ok_or_else(|| MathError::new("nCr overflow for u128"))?;
        let rem_den = (den / g) / acc_g;
        if rem_den != 1 {
            acc /= rem_den;
        }
    }
    Ok(acc)
}

pub fn n_perm_r(n: u64, r: u64) -> MathResult<u128> {
    if r > n {
        return Ok(0);
    }
    let mut acc = 1u128;
    for i in 0..r {
        acc = acc
            .checked_mul((n - i) as u128)
            .ok_or_else(|| MathError::new("nPr overflow for u128"))?;
    }
    Ok(acc)
}

pub fn catalan(n: u64) -> MathResult<u128> {
    let c = n_choose_r(2 * n, n)?;
    Ok(c / (n as u128 + 1))
}

/// Stirling numbers of the second kind S(n, k): partitions of n items into k non-empty blocks.
pub fn stirling2(n: usize, k: usize) -> MathResult<u128> {
    if k > n {
        return Ok(0);
    }
    if n == 0 && k == 0 {
        return Ok(1);
    }
    if k == 0 {
        return Ok(0);
    }
    let mut dp = vec![0u128; k + 1];
    dp[0] = 1;
    for i in 1..=n {
        for j in (1..=k.min(i)).rev() {
            let term = (j as u128)
                .checked_mul(dp[j])
                .and_then(|v| v.checked_add(dp[j - 1]))
                .ok_or_else(|| MathError::new("stirling2 overflow"))?;
            dp[j] = term;
        }
        dp[0] = 0;
    }
    Ok(dp[k])
}

/// Number of integer partitions p(n) via dynamic programming.
pub fn integer_partitions(n: usize) -> MathResult<u128> {
    let mut dp = vec![0u128; n + 1];
    dp[0] = 1;
    for k in 1..=n {
        for i in k..=n {
            dp[i] = dp[i]
                .checked_add(dp[i - k])
                .ok_or_else(|| MathError::new("partition count overflow"))?;
        }
    }
    Ok(dp[n])
}

// ───────────────────── Set Theory & Finite Categories ─────────────────────

pub fn set_union<T: Ord + Clone>(a: &BTreeSet<T>, b: &BTreeSet<T>) -> BTreeSet<T> {
    a.union(b).cloned().collect()
}

pub fn set_intersection<T: Ord + Clone>(a: &BTreeSet<T>, b: &BTreeSet<T>) -> BTreeSet<T> {
    a.intersection(b).cloned().collect()
}

pub fn set_difference<T: Ord + Clone>(a: &BTreeSet<T>, b: &BTreeSet<T>) -> BTreeSet<T> {
    a.difference(b).cloned().collect()
}

/// Verify axioms of a finite small category given morphisms `0..n` with `(src, dst)`
/// and partial composition table `comp[g][f] == Some(g∘f)`.
/// Returns the list of identity morphisms per object if valid.
pub fn verify_category(
    num_objects: usize,
    morphisms: &[(usize, usize)],
    comp: &[Vec<Option<usize>>],
) -> Result<Vec<usize>, String> {
    let n = morphisms.len();
    if comp.len() != n || comp.iter().any(|row| row.len() != n) {
        return Err("composition table dimensions must match morphism count".into());
    }
    for (i, &(s, d)) in morphisms.iter().enumerate() {
        if s >= num_objects || d >= num_objects {
            return Err(format!("morphism {} has out-of-range object ({}, {})", i, s, d));
        }
    }
    // Closure & typing: g∘f defined iff dst(f) == src(g), and src(g∘f)=src(f), dst(g∘f)=dst(g)
    for g in 0..n {
        for f in 0..n {
            let composable = morphisms[f].1 == morphisms[g].0;
            match (composable, comp[g][f]) {
                (true, Some(h)) => {
                    if h >= n {
                        return Err("composition produced invalid morphism index".into());
                    }
                    if morphisms[h] != (morphisms[f].0, morphisms[g].1) {
                        return Err(format!("typing violation for {}∘{}", g, f));
                    }
                }
                (true, None) => return Err(format!("missing composite {}∘{}", g, f)),
                (false, Some(_)) => return Err(format!("illegal composite {}∘{}", g, f)),
                (false, None) => {}
            }
        }
    }
    // Associativity: (h∘g)∘f == h∘(g∘f)
    for h in 0..n {
        for g in 0..n {
            for f in 0..n {
                if let (Some(hg), Some(gf)) = (comp[h][g], comp[g][f]) {
                    if comp[hg][f] != comp[h][gf] {
                        return Err(format!("associativity failed for ({}∘{})∘{}", h, g, f));
                    }
                }
            }
        }
    }
    // Identities: for each object x, exists id_x: x->x with f∘id_x=f and id_x∘g=g
    let mut ids = Vec::with_capacity(num_objects);
    for x in 0..num_objects {
        let found = (0..n).find(|&m| {
            if morphisms[m] != (x, x) {
                return false;
            }
            (0..n).all(|f| {
                (morphisms[f].0 != x || comp[f][m] == Some(f))
                    && (morphisms[f].1 != x || comp[m][f] == Some(f))
            })
        });
        match found {
            Some(id) => ids.push(id),
            None => return Err(format!("object {} lacks an identity morphism", x)),
        }
    }
    Ok(ids)
}

// ───────────────────────────── Graph Theory ──────────────────────────────

#[derive(Debug, Clone)]
pub struct Graph {
    pub num_nodes: usize,
    pub directed: bool,
    pub adj: Vec<Vec<(usize, f64)>>,
}

#[derive(Debug, Clone, Copy)]
struct HeapItem {
    dist: f64,
    node: usize,
}

impl PartialEq for HeapItem {
    fn eq(&self, other: &Self) -> bool {
        self.dist == other.dist && self.node == other.node
    }
}
impl Eq for HeapItem {}
impl Ord for HeapItem {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .dist
            .total_cmp(&self.dist)
            .then_with(|| other.node.cmp(&self.node))
    }
}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self { parent: (0..n).collect(), rank: vec![0; n] }
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) -> bool {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return false;
        }
        match self.rank[ra].cmp(&self.rank[rb]) {
            Ordering::Less => self.parent[ra] = rb,
            Ordering::Greater => self.parent[rb] = ra,
            Ordering::Equal => {
                self.parent[rb] = ra;
                self.rank[ra] += 1;
            }
        }
        true
    }
}

impl Graph {
    pub fn new(num_nodes: usize, directed: bool) -> Self {
        Self { num_nodes, directed, adj: vec![Vec::new(); num_nodes] }
    }

    pub fn add_edge(&mut self, u: usize, v: usize, w: f64) -> MathResult<()> {
        if u >= self.num_nodes || v >= self.num_nodes {
            return Err(MathError::new("graph node index out of bounds"));
        }
        self.adj[u].push((v, w));
        if !self.directed && u != v {
            self.adj[v].push((u, w));
        }
        Ok(())
    }

    pub fn bfs(&self, start: usize) -> MathResult<Vec<usize>> {
        if start >= self.num_nodes {
            return Err(MathError::new("start node out of bounds"));
        }
        let mut vis = vec![false; self.num_nodes];
        let mut q = VecDeque::new();
        let mut order = Vec::new();
        vis[start] = true;
        q.push_back(start);
        while let Some(u) = q.pop_front() {
            order.push(u);
            for &(v, _) in &self.adj[u] {
                if !vis[v] {
                    vis[v] = true;
                    q.push_back(v);
                }
            }
        }
        Ok(order)
    }

    pub fn dfs(&self, start: usize) -> MathResult<Vec<usize>> {
        if start >= self.num_nodes {
            return Err(MathError::new("start node out of bounds"));
        }
        let mut vis = vec![false; self.num_nodes];
        let mut stack = vec![start];
        let mut order = Vec::new();
        while let Some(u) = stack.pop() {
            if vis[u] {
                continue;
            }
            vis[u] = true;
            order.push(u);
            for &(v, _) in self.adj[u].iter().rev() {
                if !vis[v] {
                    stack.push(v);
                }
            }
        }
        Ok(order)
    }

    /// Shortest paths (distances, predecessor) via Dijkstra (non-negative weights).
    pub fn dijkstra(&self, start: usize) -> MathResult<(Vec<f64>, Vec<Option<usize>>)> {
        if start >= self.num_nodes {
            return Err(MathError::new("start node out of bounds"));
        }
        for edges in &self.adj {
            if edges.iter().any(|&(_, w)| w < 0.0 || !w.is_finite()) {
                return Err(MathError::new("dijkstra requires finite non-negative weights"));
            }
        }
        let mut dist = vec![f64::INFINITY; self.num_nodes];
        let mut prev = vec![None; self.num_nodes];
        let mut heap = BinaryHeap::new();
        dist[start] = 0.0;
        heap.push(HeapItem { dist: 0.0, node: start });
        while let Some(HeapItem { dist: d, node: u }) = heap.pop() {
            if d > dist[u] {
                continue;
            }
            for &(v, w) in &self.adj[u] {
                let nd = d + w;
                if nd < dist[v] {
                    dist[v] = nd;
                    prev[v] = Some(u);
                    heap.push(HeapItem { dist: nd, node: v });
                }
            }
        }
        Ok((dist, prev))
    }

    /// Shortest paths supporting negative weights; errors if a reachable negative cycle exists.
    pub fn bellman_ford(&self, start: usize) -> MathResult<Vec<f64>> {
        if start >= self.num_nodes {
            return Err(MathError::new("start node out of bounds"));
        }
        let mut dist = vec![f64::INFINITY; self.num_nodes];
        dist[start] = 0.0;
        for _ in 0..self.num_nodes.saturating_sub(1) {
            let mut changed = false;
            for u in 0..self.num_nodes {
                if dist[u].is_infinite() {
                    continue;
                }
                for &(v, w) in &self.adj[u] {
                    if dist[u] + w < dist[v] - 1e-12 {
                        dist[v] = dist[u] + w;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for u in 0..self.num_nodes {
            if dist[u].is_infinite() {
                continue;
            }
            for &(v, w) in &self.adj[u] {
                if dist[u] + w < dist[v] - 1e-12 {
                    return Err(MathError::new("negative-weight cycle detected"));
                }
            }
        }
        Ok(dist)
    }

    /// Minimum spanning tree (total weight, edges) via Kruskal's algorithm.
    pub fn kruskal_mst(&self) -> MathResult<(f64, Vec<(usize, usize, f64)>)> {
        let mut edges = Vec::new();
        for u in 0..self.num_nodes {
            for &(v, w) in &self.adj[u] {
                if self.directed || u <= v {
                    edges.push((u, v, w));
                }
            }
        }
        edges.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut uf = UnionFind::new(self.num_nodes);
        let mut total = 0.0;
        let mut mst = Vec::new();
        for (u, v, w) in edges {
            if uf.union(u, v) {
                total += w;
                mst.push((u, v, w));
            }
        }
        Ok((total, mst))
    }

    /// Kahn's topological sort; returns `None` if a directed cycle exists.
    pub fn topo_sort(&self) -> Option<Vec<usize>> {
        let mut indeg = vec![0usize; self.num_nodes];
        for edges in &self.adj {
            for &(v, _) in edges {
                indeg[v] += 1;
            }
        }
        let mut q = VecDeque::new();
        for (u, &d) in indeg.iter().enumerate() {
            if d == 0 {
                q.push_back(u);
            }
        }
        let mut order = Vec::with_capacity(self.num_nodes);
        while let Some(u) = q.pop_front() {
            order.push(u);
            for &(v, _) in &self.adj[u] {
                indeg[v] -= 1;
                if indeg[v] == 0 {
                    q.push_back(v);
                }
            }
        }
        if order.len() == self.num_nodes { Some(order) } else { None }
    }

    pub fn has_cycle(&self) -> bool {
        if self.directed {
            self.topo_sort().is_none()
        } else {
            let mut uf = UnionFind::new(self.num_nodes);
            for u in 0..self.num_nodes {
                for &(v, _) in &self.adj[u] {
                    if u < v && !uf.union(u, v) {
                        return true;
                    }
                    if u == v {
                        return true;
                    }
                }
            }
            false
        }
    }

    /// Strongly connected components via Tarjan's algorithm.
    pub fn tarjan_scc(&self) -> Vec<Vec<usize>> {
        struct State<'a> {
            g: &'a Graph,
            index: usize,
            indices: Vec<Option<usize>>,
            lowlink: Vec<usize>,
            on_stack: Vec<bool>,
            stack: Vec<usize>,
            sccs: Vec<Vec<usize>>,
        }
        impl<'a> State<'a> {
            fn dfs(&mut self, v: usize) {
                self.indices[v] = Some(self.index);
                self.lowlink[v] = self.index;
                self.index += 1;
                self.stack.push(v);
                self.on_stack[v] = true;
                for &(w, _) in &self.g.adj[v] {
                    if self.indices[w].is_none() {
                        self.dfs(w);
                        self.lowlink[v] = self.lowlink[v].min(self.lowlink[w]);
                    } else if self.on_stack[w] {
                        self.lowlink[v] = self.lowlink[v].min(self.indices[w].unwrap());
                    }
                }
                if self.lowlink[v] == self.indices[v].unwrap() {
                    let mut comp = Vec::new();
                    while let Some(w) = self.stack.pop() {
                        self.on_stack[w] = false;
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    comp.sort_unstable();
                    self.sccs.push(comp);
                }
            }
        }
        let mut st = State {
            g: self,
            index: 0,
            indices: vec![None; self.num_nodes],
            lowlink: vec![0; self.num_nodes],
            on_stack: vec![false; self.num_nodes],
            stack: Vec::new(),
            sccs: Vec::new(),
        };
        for v in 0..self.num_nodes {
            if st.indices[v].is_none() {
                st.dfs(v);
            }
        }
        st.sccs
    }

    pub fn is_bipartite(&self) -> bool {
        let mut color = vec![0i8; self.num_nodes];
        let mut q = VecDeque::new();
        for s in 0..self.num_nodes {
            if color[s] != 0 {
                continue;
            }
            color[s] = 1;
            q.push_back(s);
            while let Some(u) = q.pop_front() {
                for &(v, _) in &self.adj[u] {
                    if color[v] == 0 {
                        color[v] = -color[u];
                        q.push_back(v);
                    } else if color[v] == color[u] {
                        return false;
                    }
                }
            }
        }
        true
    }
}

// ───────────────────────────── Optimization ──────────────────────────────

/// Golden-section minimization of unimodal 1D function on [a, b].
pub fn golden_section_min<F: Fn(f64) -> f64>(f: F, mut a: f64, mut b: f64, tol: f64) -> (f64, f64) {
    let phi = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut c = b - phi * (b - a);
    let mut d = a + phi * (b - a);
    let mut fc = f(c);
    let mut fd = f(d);
    for _ in 0..200 {
        if (b - a).abs() < tol {
            break;
        }
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - phi * (b - a);
            fc = f(c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + phi * (b - a);
            fd = f(d);
        }
    }
    let x = 0.5 * (a + b);
    (x, f(x))
}

/// Fixed-step gradient descent using caller-supplied gradient.
pub fn gradient_descent<G: Fn(&[f64]) -> Vec<f64>>(grad: G, mut x: Vec<f64>, lr: f64, steps: usize) -> Vec<f64> {
    for _ in 0..steps {
        let g = grad(&x);
        for (xi, gi) in x.iter_mut().zip(g.iter()) {
            *xi -= lr * gi;
        }
    }
    x
}

/// Adam optimizer (Kingma & Ba) for differentiable vector objectives.
pub fn adam_minimize<G: Fn(&[f64]) -> Vec<f64>>(grad: G, mut x: Vec<f64>, lr: f64, steps: usize) -> Vec<f64> {
    let beta1: f64 = 0.9;
    let beta2: f64 = 0.999;
    let eps: f64 = 1e-8;
    let mut m = vec![0.0; x.len()];
    let mut v = vec![0.0; x.len()];
    for t in 1..=steps {
        let g = grad(&x);
        let b1_corr = 1.0 - beta1.powi(t as i32);
        let b2_corr = 1.0 - beta2.powi(t as i32);
        for i in 0..x.len() {
            m[i] = beta1 * m[i] + (1.0 - beta1) * g[i];
            v[i] = beta2 * v[i] + (1.0 - beta2) * g[i] * g[i];
            let m_hat = m[i] / b1_corr;
            let v_hat = v[i] / b2_corr;
            x[i] -= lr * m_hat / (v_hat.sqrt() + eps);
        }
    }
    x
}

/// Tableau Simplex solver: maximize `c · x` subject to `A x <= b`, `x >= 0`, `b >= 0`.
/// Uses Bland's rule to guarantee termination without cycling.
/// Returns `(optimal_value, x)`.
pub fn simplex_max(c: &[f64], a: &[Vec<f64>], b: &[f64]) -> MathResult<(f64, Vec<f64>)> {
    let n = c.len();
    let m = a.len();
    if n == 0 || m == 0 || b.len() != m || a.iter().any(|r| r.len() != n) {
        return Err(MathError::new("invalid simplex dimensions"));
    }
    if b.iter().any(|&bi| bi < -1e-12) {
        return Err(MathError::new("simplex_max requires b >= 0 (standard form)"));
    }
    let cols = n + m;
    // Tableau has m constraint rows + 1 objective row; last column is RHS.
    let mut tab = vec![vec![0.0; cols + 1]; m + 1];
    let mut basis = vec![0usize; m];
    for i in 0..m {
        for j in 0..n {
            tab[i][j] = a[i][j];
        }
        tab[i][n + i] = 1.0;
        tab[i][cols] = b[i].max(0.0);
        basis[i] = n + i;
    }
    for j in 0..n {
        tab[m][j] = -c[j];
    }

    for _iter in 0..10_000 {
        // Bland's rule: lowest-index column with negative reduced cost.
        let enter = match (0..cols).find(|&j| tab[m][j] < -1e-9) {
            Some(j) => j,
            None => {
                let mut x = vec![0.0; n];
                for i in 0..m {
                    if basis[i] < n {
                        x[basis[i]] = tab[i][cols];
                    }
                }
                return Ok((tab[m][cols], x));
            }
        };
        // Minimum ratio test with Bland tie-breaking by lowest basis variable index.
        let mut leave: Option<usize> = None;
        let mut best_ratio = f64::INFINITY;
        for i in 0..m {
            let aij = tab[i][enter];
            if aij > 1e-9 {
                let ratio = tab[i][cols] / aij;
                if ratio < best_ratio - 1e-11
                    || ((ratio - best_ratio).abs() <= 1e-11 && leave.map_or(true, |l| basis[i] < basis[l]))
                {
                    best_ratio = ratio;
                    leave = Some(i);
                }
            }
        }
        let leave_row = leave.ok_or_else(|| MathError::new("LP is unbounded"))?;
        let piv = tab[leave_row][enter];
        for j in 0..=cols {
            tab[leave_row][j] /= piv;
        }
        for i in 0..=m {
            if i == leave_row {
                continue;
            }
            let factor = tab[i][enter];
            if factor.abs() > 1e-15 {
                for j in 0..=cols {
                    tab[i][j] -= factor * tab[leave_row][j];
                }
            }
        }
        basis[leave_row] = enter;
    }
    Err(MathError::new("simplex iteration limit exceeded"))
}

// ───────────────────────────── Game Theory ───────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Nash2x2 {
    pub pure_equilibria: Vec<(usize, usize)>,
    /// Mixed equilibrium `(p_row0, q_col0)` if interior (0 < p, q < 1) exists.
    pub mixed: Option<(f64, f64)>,
}

/// Analyze a 2x2 bimatrix game with row payoffs `a[r][c]` and column payoffs `b[r][c]`.
pub fn nash_2x2(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> Nash2x2 {
    let eps = 1e-12;
    let mut pure = Vec::new();
    for r in 0..2 {
        for c in 0..2 {
            let row_br = a[r][c] + eps >= a[1 - r][c];
            let col_br = b[r][c] + eps >= b[r][1 - c];
            if row_br && col_br {
                pure.push((r, c));
            }
        }
    }
    // Row mixes (p, 1-p) to make col indifferent:
    // p*b00 + (1-p)*b10 = p*b01 + (1-p)*b11
    let den_p = (b[0][0] - b[0][1]) - (b[1][0] - b[1][1]);
    let den_q = (a[0][0] - a[1][0]) - (a[0][1] - a[1][1]);
    let mixed = if den_p.abs() > eps && den_q.abs() > eps {
        let p = (b[1][1] - b[1][0]) / den_p;
        let q = (a[1][1] - a[0][1]) / den_q;
        if p > 0.0 && p < 1.0 && q > 0.0 && q < 1.0 {
            Some((p, q))
        } else {
            None
        }
    } else {
        None
    };
    Nash2x2 { pure_equilibria: pure, mixed }
}

// ─────────────────────────── Chaos & Fractals ────────────────────────────

/// Lyapunov exponent estimate for logistic map x_{n+1} = r * x_n * (1 - x_n).
pub fn logistic_lyapunov(r: f64, x0: f64, burn_in: usize, samples: usize) -> MathResult<f64> {
    if samples == 0 {
        return Err(MathError::new("samples must be > 0"));
    }
    let mut x = x0;
    for _ in 0..burn_in {
        x = r * x * (1.0 - x);
    }
    let mut sum = 0.0;
    for _ in 0..samples {
        let deriv = (r * (1.0 - 2.0 * x)).abs().max(1e-15);
        sum += deriv.ln();
        x = r * x * (1.0 - x);
    }
    Ok(sum / samples as f64)
}

/// Mandelbrot set escape iteration count for complex point c = re + im*i.
pub fn mandelbrot_escape(re: f64, im: f64, max_iter: u32) -> u32 {
    let (mut zx, mut zy) = (0.0, 0.0);
    for i in 0..max_iter {
        let xx = zx * zx;
        let yy = zy * zy;
        if xx + yy > 4.0 {
            return i;
        }
        zy = 2.0 * zx * zy + im;
        zx = xx - yy + re;
    }
    max_iter
}

/// Integrate the Lorenz chaotic system via RK4.
pub fn lorenz_rk4(y0: [f64; 3], sigma: f64, rho: f64, beta: f64, dt: f64, steps: usize) -> [f64; 3] {
    let out = rk4_integrate(
        |_t, y| {
            vec![
                sigma * (y[1] - y[0]),
                y[0] * (rho - y[2]) - y[1],
                y[0] * y[1] - beta * y[2],
            ]
        },
        0.0,
        &y0,
        dt,
        steps,
    );
    [out[0], out[1], out[2]]
}
