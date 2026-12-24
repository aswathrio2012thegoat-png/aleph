//! Temporal Logic (finite-trace LTL: X, F, G, U, R) and Modal Logic
//! (Kripke frames with Box □, Diamond ◇, and T/B/S4/S5 frame axiom checkers).

use std::collections::BTreeSet;

// ────────────────────────── Finite-Trace LTL ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ltl {
    Const(bool),
    Atom(String),
    Not(Box<Ltl>),
    And(Box<Ltl>, Box<Ltl>),
    Or(Box<Ltl>, Box<Ltl>),
    Implies(Box<Ltl>, Box<Ltl>),
    Next(Box<Ltl>),
    Eventually(Box<Ltl>),
    Globally(Box<Ltl>),
    Until(Box<Ltl>, Box<Ltl>),
    Release(Box<Ltl>, Box<Ltl>),
}

impl Ltl {
    pub fn atom(s: impl Into<String>) -> Self { Self::Atom(s.into()) }
    pub fn not(a: Ltl) -> Self { Self::Not(Box::new(a)) }
    pub fn and(a: Ltl, b: Ltl) -> Self { Self::And(Box::new(a), Box::new(b)) }
    pub fn or(a: Ltl, b: Ltl) -> Self { Self::Or(Box::new(a), Box::new(b)) }
    pub fn implies(a: Ltl, b: Ltl) -> Self { Self::Implies(Box::new(a), Box::new(b)) }
    pub fn next(a: Ltl) -> Self { Self::Next(Box::new(a)) }
    pub fn eventually(a: Ltl) -> Self { Self::Eventually(Box::new(a)) }
    pub fn globally(a: Ltl) -> Self { Self::Globally(Box::new(a)) }
    pub fn until(a: Ltl, b: Ltl) -> Self { Self::Until(Box::new(a), Box::new(b)) }
    pub fn release(a: Ltl, b: Ltl) -> Self { Self::Release(Box::new(a), Box::new(b)) }
}

/// Evaluate finite-trace LTL formula at position `pos` over `trace` (each state is a set of true atoms).
pub fn eval_ltl(formula: &Ltl, trace: &[BTreeSet<String>], pos: usize) -> bool {
    let n = trace.len();
    if pos >= n {
        return false;
    }
    match formula {
        Ltl::Const(b) => *b,
        Ltl::Atom(a) => trace[pos].contains(a),
        Ltl::Not(p) => !eval_ltl(p, trace, pos),
        Ltl::And(a, b) => eval_ltl(a, trace, pos) && eval_ltl(b, trace, pos),
        Ltl::Or(a, b) => eval_ltl(a, trace, pos) || eval_ltl(b, trace, pos),
        Ltl::Implies(a, b) => !eval_ltl(a, trace, pos) || eval_ltl(b, trace, pos),
        Ltl::Next(p) => pos + 1 < n && eval_ltl(p, trace, pos + 1),
        Ltl::Eventually(p) => (pos..n).any(|i| eval_ltl(p, trace, i)),
        Ltl::Globally(p) => (pos..n).all(|i| eval_ltl(p, trace, i)),
        Ltl::Until(a, b) => {
            for j in pos..n {
                if eval_ltl(b, trace, j) {
                    return (pos..j).all(|i| eval_ltl(a, trace, i));
                }
            }
            false
        }
        Ltl::Release(a, b) => {
            // a R b ≡ ¬(¬a U ¬b)
            for j in pos..n {
                if !eval_ltl(b, trace, j) {
                    return (pos..j).any(|i| eval_ltl(a, trace, i));
                }
            }
            true
        }
    }
}

pub fn check_ltl(formula: &Ltl, trace: &[BTreeSet<String>]) -> bool {
    !trace.is_empty() && eval_ltl(formula, trace, 0)
}

// ───────────────────────── Kripke Modal Logic ────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    Const(bool),
    Atom(String),
    Not(Box<Modal>),
    And(Box<Modal>, Box<Modal>),
    Or(Box<Modal>, Box<Modal>),
    Implies(Box<Modal>, Box<Modal>),
    Box(Box<Modal>),     // □ necessity
    Diamond(Box<Modal>), // ◇ possibility
}

impl Modal {
    pub fn atom(s: impl Into<String>) -> Self { Self::Atom(s.into()) }
    pub fn not(a: Modal) -> Self { Self::Not(Box::new(a)) }
    pub fn and(a: Modal, b: Modal) -> Self { Self::And(Box::new(a), Box::new(b)) }
    pub fn or(a: Modal, b: Modal) -> Self { Self::Or(Box::new(a), Box::new(b)) }
    pub fn implies(a: Modal, b: Modal) -> Self { Self::Implies(Box::new(a), Box::new(b)) }
    pub fn nec(a: Modal) -> Self { Self::Box(Box::new(a)) }
    pub fn pos(a: Modal) -> Self { Self::Diamond(Box::new(a)) }
}

#[derive(Debug, Clone)]
pub struct KripkeModel {
    pub num_worlds: usize,
    pub rel: Vec<Vec<usize>>, // adjacency list: accessible worlds from w
    pub valuation: Vec<BTreeSet<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameProperties {
    pub reflexive: bool,  // T
    pub symmetric: bool,  // B
    pub transitive: bool, // 4
    pub serial: bool,     // D
    pub is_s4: bool,
    pub is_s5: bool,
}

impl KripkeModel {
    pub fn new(num_worlds: usize) -> Self {
        Self {
            num_worlds,
            rel: vec![Vec::new(); num_worlds],
            valuation: vec![BTreeSet::new(); num_worlds],
        }
    }

    pub fn add_access(&mut self, from: usize, to: usize) {
        if from < self.num_worlds && to < self.num_worlds && !self.rel[from].contains(&to) {
            self.rel[from].push(to);
        }
    }

    pub fn set_true(&mut self, world: usize, atom: impl Into<String>) {
        if world < self.num_worlds {
            self.valuation[world].insert(atom.into());
        }
    }

    pub fn eval(&self, world: usize, formula: &Modal) -> bool {
        if world >= self.num_worlds {
            return false;
        }
        match formula {
            Modal::Const(b) => *b,
            Modal::Atom(a) => self.valuation[world].contains(a),
            Modal::Not(p) => !self.eval(world, p),
            Modal::And(a, b) => self.eval(world, a) && self.eval(world, b),
            Modal::Or(a, b) => self.eval(world, a) || self.eval(world, b),
            Modal::Implies(a, b) => !self.eval(world, a) || self.eval(world, b),
            Modal::Box(p) => self.rel[world].iter().all(|&next| self.eval(next, p)),
            Modal::Diamond(p) => self.rel[world].iter().any(|&next| self.eval(next, p)),
        }
    }

    pub fn valid_everywhere(&self, formula: &Modal) -> bool {
        (0..self.num_worlds).all(|w| self.eval(w, formula))
    }

    pub fn frame_properties(&self) -> FrameProperties {
        let n = self.num_worlds;
        let has = |u: usize, v: usize| self.rel[u].contains(&v);
        let reflexive = (0..n).all(|u| has(u, u));
        let serial = (0..n).all(|u| !self.rel[u].is_empty());
        let symmetric = (0..n).all(|u| self.rel[u].iter().all(|&v| has(v, u)));
        let transitive = (0..n).all(|u| {
            self.rel[u].iter().all(|&v| self.rel[v].iter().all(|&w| has(u, w)))
        });
        FrameProperties {
            reflexive,
            symmetric,
            transitive,
            serial,
            is_s4: reflexive && transitive,
            is_s5: reflexive && symmetric && transitive,
        }
    }
}
