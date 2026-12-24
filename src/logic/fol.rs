//! First-Order Logic, Rule-Based Reasoning, Constraint Logic (CSP), and Type Logic:
//! - Terms & atomic predicates
//! - Robinson unification with occurs check
//! - Horn-clause / Datalog forward-chaining engine with proof traces & contradiction detection
//! - AC-3 arc consistency + MRV backtracking CSP solver
//! - Simply Typed Lambda Calculus (STLC) type inference & checking

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

// ─────────────────────── First-Order Terms & Atoms ───────────────────────

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Term {
    Var(String),
    Func(String, Vec<Term>),
}

impl Term {
    pub fn var(name: impl Into<String>) -> Self { Self::Var(name.into()) }
    pub fn sym(name: impl Into<String>) -> Self { Self::Func(name.into(), Vec::new()) }
    pub fn app(name: impl Into<String>, args: Vec<Term>) -> Self { Self::Func(name.into(), args) }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Term::Var(v) => write!(f, "?{}", v),
            Term::Func(name, args) if args.is_empty() => write!(f, "{}", name),
            Term::Func(name, args) => {
                let s: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                write!(f, "{}({})", name, s.join(", "))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Atom {
    pub pred: String,
    pub args: Vec<Term>,
}

impl Atom {
    pub fn new(pred: impl Into<String>, args: Vec<Term>) -> Self {
        Self { pred: pred.into(), args }
    }
}

impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s: Vec<String> = self.args.iter().map(|a| a.to_string()).collect();
        write!(f, "{}({})", self.pred, s.join(", "))
    }
}

pub type Subst = BTreeMap<String, Term>;

pub fn apply_term(t: &Term, s: &Subst) -> Term {
    match t {
        Term::Var(v) => match s.get(v) {
            Some(bound) => apply_term(bound, s),
            None => t.clone(),
        },
        Term::Func(f, args) => Term::Func(f.clone(), args.iter().map(|a| apply_term(a, s)).collect()),
    }
}

pub fn apply_atom(a: &Atom, s: &Subst) -> Atom {
    Atom { pred: a.pred.clone(), args: a.args.iter().map(|t| apply_term(t, s)).collect() }
}

fn occurs(var: &str, t: &Term, s: &Subst) -> bool {
    match apply_term(t, s) {
        Term::Var(v) => v == var,
        Term::Func(_, args) => args.iter().any(|a| occurs(var, a, s)),
    }
}

/// Robinson unification with occurs check.
pub fn unify(a: &Term, b: &Term, s: &mut Subst) -> bool {
    let ta = apply_term(a, s);
    let tb = apply_term(b, s);
    if ta == tb {
        return true;
    }
    match (ta, tb) {
        (Term::Var(v), other) | (other, Term::Var(v)) => {
            if occurs(&v, &other, s) {
                return false;
            }
            s.insert(v, other);
            true
        }
        (Term::Func(fa, aa), Term::Func(fb, ab)) => {
            if fa != fb || aa.len() != ab.len() {
                return false;
            }
            for (x, y) in aa.iter().zip(ab.iter()) {
                if !unify(x, y, s) {
                    return false;
                }
            }
            true
        }
    }
}

pub fn unify_atoms(a: &Atom, b: &Atom, s: &mut Subst) -> bool {
    if a.pred != b.pred || a.args.len() != b.args.len() {
        return false;
    }
    for (x, y) in a.args.iter().zip(b.args.iter()) {
        if !unify(x, y, s) {
            return false;
        }
    }
    true
}

// ────────────── Horn-Clause / Datalog Forward-Chaining KB ───────────────

/// Horn rule: `head :- body[0], body[1], ...`. If `head` is `None`, the rule is
/// an integrity constraint asserting that `body` represents a contradiction (⊥).
#[derive(Debug, Clone)]
pub struct Rule {
    pub name: String,
    pub head: Option<Atom>,
    pub body: Vec<Atom>,
}

#[derive(Debug, Clone)]
pub struct SaturationReport {
    pub facts: BTreeSet<Atom>,
    pub contradiction: Option<String>,
    pub proof_steps: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct KnowledgeBase {
    pub facts: BTreeSet<Atom>,
    pub rules: Vec<Rule>,
}

impl KnowledgeBase {
    pub fn new() -> Self { Self::default() }
    pub fn add_fact(&mut self, a: Atom) { self.facts.insert(a); }
    pub fn add_rule(&mut self, name: impl Into<String>, head: Option<Atom>, body: Vec<Atom>) {
        self.rules.push(Rule { name: name.into(), head, body });
    }

    /// Forward-chain to least fixed point (bounded by `max_steps` new facts).
    pub fn saturate(&self, max_steps: usize) -> SaturationReport {
        let mut facts = self.facts.clone();
        let mut proof_steps = Vec::new();
        let mut derived = 0usize;

        loop {
            let snapshot: Vec<Atom> = facts.iter().cloned().collect();
            let mut new_facts: Vec<(Atom, String)> = Vec::new();
            let mut contradiction = None;

            for rule in &self.rules {
                let mut substs = Vec::new();
                match_body(&rule.body, 0, &snapshot, &Subst::new(), &mut substs);
                for s in substs {
                    match &rule.head {
                        None => {
                            let witness: Vec<String> = rule.body.iter().map(|b| apply_atom(b, &s).to_string()).collect();
                            contradiction = Some(format!(
                                "contradiction by rule '{}' from [{}]",
                                rule.name,
                                witness.join(", ")
                            ));
                            break;
                        }
                        Some(h) => {
                            let inst = apply_atom(h, &s);
                            if !facts.contains(&inst) && !new_facts.iter().any(|(a, _)| a == &inst) {
                                let via = if rule.body.is_empty() {
                                    format!("{} (axiom)", rule.name)
                                } else {
                                    let ws: Vec<String> = rule.body.iter().map(|b| apply_atom(b, &s).to_string()).collect();
                                    format!("{} from [{}]", rule.name, ws.join(", "))
                                };
                                new_facts.push((inst, via));
                            }
                        }
                    }
                }
                if contradiction.is_some() {
                    break;
                }
            }

            if let Some(c) = contradiction {
                return SaturationReport { facts, contradiction: Some(c), proof_steps };
            }
            if new_facts.is_empty() || derived >= max_steps {
                break;
            }
            for (atom, via) in new_facts {
                if derived >= max_steps {
                    break;
                }
                proof_steps.push(format!("{} <= {}", atom, via));
                facts.insert(atom);
                derived += 1;
            }
        }
        SaturationReport { facts, contradiction: None, proof_steps }
    }

    /// Return all variable substitutions making `goal` match derived facts.
    pub fn query(&self, goal: &Atom, max_steps: usize) -> Vec<Subst> {
        let rep = self.saturate(max_steps);
        let mut out = Vec::new();
        for f in &rep.facts {
            let mut s = Subst::new();
            if unify_atoms(goal, f, &mut s) {
                out.push(s);
            }
        }
        out
    }
}

fn match_body(body: &[Atom], idx: usize, facts: &[Atom], cur: &Subst, out: &mut Vec<Subst>) {
    if idx == body.len() {
        out.push(cur.clone());
        return;
    }
    let target = apply_atom(&body[idx], cur);
    for f in facts {
        let mut next = cur.clone();
        if unify_atoms(&target, f, &mut next) {
            match_body(body, idx + 1, facts, &next, out);
        }
    }
}

// ─────────────── Finite-Domain CSP Solver (AC-3 + MRV) ──────────────────

pub type BinPred = fn(i64, i64) -> bool;

#[derive(Clone)]
pub struct CspConstraint {
    pub x: usize,
    pub y: usize,
    pub pred: BinPred,
}

#[derive(Clone)]
pub struct Csp {
    pub domains: Vec<Vec<i64>>,
    pub constraints: Vec<CspConstraint>,
}

impl Csp {
    pub fn new(domains: Vec<Vec<i64>>) -> Self {
        Self { domains, constraints: Vec::new() }
    }

    /// Add symmetric constraint `(x, y)` such that `pred(vx, vy)` must hold.
    pub fn add_constraint(&mut self, x: usize, y: usize, pred: BinPred) {
        self.constraints.push(CspConstraint { x, y, pred });
    }

    fn holds(&self, x: usize, vx: i64, y: usize, vy: i64) -> bool {
        for c in &self.constraints {
            if c.x == x && c.y == y && !(c.pred)(vx, vy) {
                return false;
            }
            if c.x == y && c.y == x && !(c.pred)(vy, vx) {
                return false;
            }
        }
        true
    }

    fn ac3(&self, doms: &mut [Vec<i64>]) -> bool {
        let mut q = VecDeque::new();
        for c in &self.constraints {
            q.push_back((c.x, c.y));
            q.push_back((c.y, c.x));
        }
        while let Some((xi, xj)) = q.pop_front() {
            let before = doms[xi].len();
            let dj = doms[xj].clone();
            doms[xi].retain(|&vx| dj.iter().any(|&vy| self.holds(xi, vx, xj, vy)));
            if doms[xi].is_empty() {
                return false;
            }
            if doms[xi].len() < before {
                for c in &self.constraints {
                    if c.y == xi && c.x != xj {
                        q.push_back((c.x, xi));
                    } else if c.x == xi && c.y != xj {
                        q.push_back((c.y, xi));
                    }
                }
            }
        }
        true
    }

    pub fn solve(&self) -> Option<Vec<i64>> {
        let mut doms = self.domains.clone();
        if !self.ac3(&mut doms) {
            return None;
        }
        self.backtrack(&mut doms)
    }

    fn backtrack(&self, doms: &mut [Vec<i64>]) -> Option<Vec<i64>> {
        // MRV: choose unassigned variable (domain len > 1) with smallest domain.
        let mut pick: Option<usize> = None;
        for (i, d) in doms.iter().enumerate() {
            if d.is_empty() {
                return None;
            }
            if d.len() > 1 && pick.map_or(true, |p| d.len() < doms[p].len()) {
                pick = Some(i);
            }
        }
        let var = match pick {
            None => return Some(doms.iter().map(|d| d[0]).collect()),
            Some(v) => v,
        };
        let vals = doms[var].clone();
        for v in vals {
            let mut next = doms.to_vec();
            next[var] = vec![v];
            if self.ac3(&mut next) {
                if let Some(sol) = self.backtrack(&mut next) {
                    return Some(sol);
                }
            }
        }
        None
    }
}

// ──────────────────── Higher-Order / STLC Type Logic ────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimpleType {
    Base(String),
    Arrow(Box<SimpleType>, Box<SimpleType>),
}

impl SimpleType {
    pub fn arrow(a: SimpleType, b: SimpleType) -> Self {
        Self::Arrow(Box::new(a), Box::new(b))
    }
}

#[derive(Debug, Clone)]
pub enum LambdaTerm {
    Var(String),
    Lam(String, SimpleType, Box<LambdaTerm>),
    App(Box<LambdaTerm>, Box<LambdaTerm>),
}

/// Simply Typed Lambda Calculus type checker (Curry-Howard intuitionistic logic verifier).
pub fn typecheck_stlc(term: &LambdaTerm, ctx: &BTreeMap<String, SimpleType>) -> Result<SimpleType, String> {
    match term {
        LambdaTerm::Var(v) => ctx.get(v).cloned().ok_or_else(|| format!("unbound variable '{}'", v)),
        LambdaTerm::Lam(x, ty, body) => {
            let mut ext = ctx.clone();
            ext.insert(x.clone(), ty.clone());
            let ret = typecheck_stlc(body, &ext)?;
            Ok(SimpleType::arrow(ty.clone(), ret))
        }
        LambdaTerm::App(f, arg) => {
            let ft = typecheck_stlc(f, ctx)?;
            let at = typecheck_stlc(arg, ctx)?;
            match ft {
                SimpleType::Arrow(dom, cod) if *dom == at => Ok(*cod),
                SimpleType::Arrow(dom, _) => Err(format!("type mismatch: expected {:?}, got {:?}", dom, at)),
                other => Err(format!("cannot apply non-function type {:?}", other)),
            }
        }
    }
}
