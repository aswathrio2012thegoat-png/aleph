//! Propositional & Boolean Logic: AST, recursive-descent parser, NNF, CNF,
//! Tseitin equisatisfiable CNF encoding, DPLL SAT solver (unit propagation +
//! pure-literal elimination), tautology, contradiction, and equivalence checkers.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prop {
    Const(bool),
    Var(String),
    Not(Box<Prop>),
    And(Box<Prop>, Box<Prop>),
    Or(Box<Prop>, Box<Prop>),
    Implies(Box<Prop>, Box<Prop>),
    Iff(Box<Prop>, Box<Prop>),
    Xor(Box<Prop>, Box<Prop>),
}

impl Prop {
    pub fn var(name: impl Into<String>) -> Self { Self::Var(name.into()) }
    pub fn not(p: Prop) -> Self { Self::Not(Box::new(p)) }
    pub fn and(a: Prop, b: Prop) -> Self { Self::And(Box::new(a), Box::new(b)) }
    pub fn or(a: Prop, b: Prop) -> Self { Self::Or(Box::new(a), Box::new(b)) }
    pub fn implies(a: Prop, b: Prop) -> Self { Self::Implies(Box::new(a), Box::new(b)) }
    pub fn iff(a: Prop, b: Prop) -> Self { Self::Iff(Box::new(a), Box::new(b)) }
    pub fn xor(a: Prop, b: Prop) -> Self { Self::Xor(Box::new(a), Box::new(b)) }

    pub fn eval(&self, env: &BTreeMap<String, bool>) -> Result<bool, String> {
        Ok(match self {
            Self::Const(b) => *b,
            Self::Var(v) => *env.get(v).ok_or_else(|| format!("unbound variable '{}'", v))?,
            Self::Not(p) => !p.eval(env)?,
            Self::And(a, b) => a.eval(env)? && b.eval(env)?,
            Self::Or(a, b) => a.eval(env)? || b.eval(env)?,
            Self::Implies(a, b) => !a.eval(env)? || b.eval(env)?,
            Self::Iff(a, b) => a.eval(env)? == b.eval(env)?,
            Self::Xor(a, b) => a.eval(env)? ^ b.eval(env)?,
        })
    }

    pub fn vars(&self) -> BTreeSet<String> {
        let mut s = BTreeSet::new();
        self.collect_vars(&mut s);
        s
    }

    fn collect_vars(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Const(_) => {}
            Self::Var(v) => { out.insert(v.clone()); }
            Self::Not(p) => p.collect_vars(out),
            Self::And(a, b) | Self::Or(a, b) | Self::Implies(a, b) | Self::Iff(a, b) | Self::Xor(a, b) => {
                a.collect_vars(out);
                b.collect_vars(out);
            }
        }
    }

    pub fn size(&self) -> usize {
        match self {
            Self::Const(_) | Self::Var(_) => 1,
            Self::Not(p) => 1 + p.size(),
            Self::And(a, b) | Self::Or(a, b) | Self::Implies(a, b) | Self::Iff(a, b) | Self::Xor(a, b) => {
                1 + a.size() + b.size()
            }
        }
    }
}

impl fmt::Display for Prop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Const(b) => write!(f, "{}", b),
            Self::Var(v) => write!(f, "{}", v),
            Self::Not(p) => write!(f, "!{}", p),
            Self::And(a, b) => write!(f, "({} & {})", a, b),
            Self::Or(a, b) => write!(f, "({} | {})", a, b),
            Self::Implies(a, b) => write!(f, "({} -> {})", a, b),
            Self::Iff(a, b) => write!(f, "({} <-> {})", a, b),
            Self::Xor(a, b) => write!(f, "({} ^ {})", a, b),
        }
    }
}

/// Positive integer variable IDs >= 1; negative literal means negation.
pub type Lit = i32;
pub type Clause = Vec<Lit>;

#[derive(Debug, Clone)]
pub struct Cnf {
    pub num_vars: usize,
    pub var_names: Vec<String>,
    pub clauses: Vec<Clause>,
    /// Number of original (non-Tseitin-auxiliary) variables.
    pub original_vars: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SatResult {
    Sat(BTreeMap<String, bool>),
    Unsat,
}

/// Convert formula to Negation Normal Form (eliminating ->, <->, ^).
pub fn to_nnf(p: &Prop) -> Prop {
    match p {
        Prop::Const(_) | Prop::Var(_) => p.clone(),
        Prop::Implies(a, b) => to_nnf(&Prop::or(Prop::not((**a).clone()), (**b).clone())),
        Prop::Iff(a, b) => {
            let l = Prop::and((**a).clone(), (**b).clone());
            let r = Prop::and(Prop::not((**a).clone()), Prop::not((**b).clone()));
            to_nnf(&Prop::or(l, r))
        }
        Prop::Xor(a, b) => {
            let l = Prop::and((**a).clone(), Prop::not((**b).clone()));
            let r = Prop::and(Prop::not((**a).clone()), (**b).clone());
            to_nnf(&Prop::or(l, r))
        }
        Prop::And(a, b) => Prop::and(to_nnf(a), to_nnf(b)),
        Prop::Or(a, b) => Prop::or(to_nnf(a), to_nnf(b)),
        Prop::Not(inner) => match inner.as_ref() {
            Prop::Const(b) => Prop::Const(!b),
            Prop::Var(_) => p.clone(),
            Prop::Not(x) => to_nnf(x),
            Prop::And(a, b) => Prop::or(to_nnf(&Prop::not((**a).clone())), to_nnf(&Prop::not((**b).clone()))),
            Prop::Or(a, b) => Prop::and(to_nnf(&Prop::not((**a).clone())), to_nnf(&Prop::not((**b).clone()))),
            Prop::Implies(a, b) => Prop::and(to_nnf(a), to_nnf(&Prop::not((**b).clone()))),
            Prop::Iff(a, b) => to_nnf(&Prop::xor((**a).clone(), (**b).clone())),
            Prop::Xor(a, b) => to_nnf(&Prop::iff((**a).clone(), (**b).clone())),
        },
    }
}

/// Linear-size equisatisfiable Tseitin CNF encoding.
pub fn tseitin_cnf(p: &Prop) -> Cnf {
    let mut name_to_id: BTreeMap<String, i32> = BTreeMap::new();
    let mut var_names: Vec<String> = Vec::new();
    for v in p.vars() {
        let id = (var_names.len() + 1) as i32;
        name_to_id.insert(v.clone(), id);
        var_names.push(v);
    }
    let original_vars = var_names.len();
    let mut clauses: Vec<Clause> = Vec::new();

    fn fresh_aux(var_names: &mut Vec<String>) -> i32 {
        let id = (var_names.len() + 1) as i32;
        var_names.push(format!("$t{}", id));
        id
    }

    fn enc(
        p: &Prop,
        map: &BTreeMap<String, i32>,
        var_names: &mut Vec<String>,
        clauses: &mut Vec<Clause>,
    ) -> i32 {
        match p {
            Prop::Const(true) => {
                let x = fresh_aux(var_names);
                clauses.push(vec![x]);
                x
            }
            Prop::Const(false) => {
                let x = fresh_aux(var_names);
                clauses.push(vec![-x]);
                x
            }
            Prop::Var(v) => map[v],
            Prop::Not(a) => -enc(a, map, var_names, clauses),
            Prop::And(a, b) => {
                let la = enc(a, map, var_names, clauses);
                let lb = enc(b, map, var_names, clauses);
                let x = fresh_aux(var_names);
                clauses.push(vec![-x, la]);
                clauses.push(vec![-x, lb]);
                clauses.push(vec![x, -la, -lb]);
                x
            }
            Prop::Or(a, b) => {
                let la = enc(a, map, var_names, clauses);
                let lb = enc(b, map, var_names, clauses);
                let x = fresh_aux(var_names);
                clauses.push(vec![x, -la]);
                clauses.push(vec![x, -lb]);
                clauses.push(vec![-x, la, lb]);
                x
            }
            Prop::Implies(a, b) => {
                let la = enc(a, map, var_names, clauses);
                let lb = enc(b, map, var_names, clauses);
                let x = fresh_aux(var_names);
                clauses.push(vec![x, la]);
                clauses.push(vec![x, -lb]);
                clauses.push(vec![-x, -la, lb]);
                x
            }
            Prop::Iff(a, b) => {
                let la = enc(a, map, var_names, clauses);
                let lb = enc(b, map, var_names, clauses);
                let x = fresh_aux(var_names);
                clauses.push(vec![-x, -la, lb]);
                clauses.push(vec![-x, la, -lb]);
                clauses.push(vec![x, la, lb]);
                clauses.push(vec![x, -la, -lb]);
                x
            }
            Prop::Xor(a, b) => {
                let la = enc(a, map, var_names, clauses);
                let lb = enc(b, map, var_names, clauses);
                let x = fresh_aux(var_names);
                clauses.push(vec![-x, la, lb]);
                clauses.push(vec![-x, -la, -lb]);
                clauses.push(vec![x, -la, lb]);
                clauses.push(vec![x, la, -lb]);
                x
            }
        }
    }

    let root = enc(p, &name_to_id, &mut var_names, &mut clauses);
    clauses.push(vec![root]);
    Cnf { num_vars: var_names.len(), var_names, clauses, original_vars }
}

/// Standard distributive CNF (best for small formulas and inspecting clauses).
pub fn to_cnf_clauses(p: &Prop) -> Cnf {
    fn dist(a: Vec<Vec<Lit>>, b: Vec<Vec<Lit>>) -> Vec<Vec<Lit>> {
        let mut out = Vec::new();
        for c1 in &a {
            for c2 in &b {
                let mut c = c1.clone();
                for &lit in c2 {
                    if !c.contains(&lit) {
                        c.push(lit);
                    }
                }
                // Drop tautological clauses (x | !x)
                let taut = c.iter().any(|&l| c.contains(&-l));
                if !taut {
                    out.push(c);
                }
            }
        }
        out
    }
    fn go(p: &Prop, map: &BTreeMap<String, i32>) -> Vec<Vec<Lit>> {
        match p {
            Prop::Const(true) => vec![],
            Prop::Const(false) => vec![vec![]],
            Prop::Var(v) => vec![vec![map[v]]],
            Prop::Not(inner) => match inner.as_ref() {
                Prop::Var(v) => vec![vec![-map[v]]],
                _ => unreachable!("NNF invariant"),
            },
            Prop::And(a, b) => {
                let mut out = go(a, map);
                out.extend(go(b, map));
                out
            }
            Prop::Or(a, b) => dist(go(a, map), go(b, map)),
            _ => unreachable!("NNF invariant"),
        }
    }
    let nnf = to_nnf(p);
    let var_names: Vec<String> = nnf.vars().into_iter().collect();
    let map: BTreeMap<String, i32> = var_names.iter().enumerate().map(|(i, n)| (n.clone(), (i + 1) as i32)).collect();
    let clauses = go(&nnf, &map);
    let n = var_names.len();
    Cnf { num_vars: n, var_names, clauses, original_vars: n }
}

/// DPLL SAT solver with unit propagation and pure-literal elimination.
pub fn dpll_solve_cnf(cnf: &Cnf) -> Option<Vec<bool>> {
    let mut assign = vec![None; cnf.num_vars + 1];
    if dpll_rec(&cnf.clauses, &mut assign, cnf.num_vars) {
        Some(assign.into_iter().map(|v| v.unwrap_or(false)).collect())
    } else {
        None
    }
}

fn dpll_rec(clauses: &[Clause], assign: &mut Vec<Option<bool>>, num_vars: usize) -> bool {
    let mut changed = true;
    let mut trail: Vec<usize> = Vec::new();
    while changed {
        changed = false;
        // 1. Evaluate clauses & unit propagation
        let mut all_sat = true;
        for c in clauses {
            let mut sat = false;
            let mut unassigned_lit = 0i32;
            let mut unassigned_cnt = 0usize;
            for &lit in c {
                let v = lit.unsigned_abs() as usize;
                match assign[v] {
                    Some(val) => {
                        let lit_val = if lit > 0 { val } else { !val };
                        if lit_val {
                            sat = true;
                            break;
                        }
                    }
                    None => {
                        unassigned_cnt += 1;
                        unassigned_lit = lit;
                    }
                }
            }
            if sat {
                continue;
            }
            all_sat = false;
            if unassigned_cnt == 0 {
                // Conflict -> backtrack trail
                for v in trail {
                    assign[v] = None;
                }
                return false;
            }
            if unassigned_cnt == 1 {
                let v = unassigned_lit.unsigned_abs() as usize;
                assign[v] = Some(unassigned_lit > 0);
                trail.push(v);
                changed = true;
            }
        }
        if all_sat {
            return true;
        }
        // 2. Pure-literal elimination on unresolved clauses
        if !changed {
            let mut pos = vec![false; num_vars + 1];
            let mut neg = vec![false; num_vars + 1];
            for c in clauses {
                let sat = c.iter().any(|&lit| {
                    assign[lit.unsigned_abs() as usize].map_or(false, |val| if lit > 0 { val } else { !val })
                });
                if sat {
                    continue;
                }
                for &lit in c {
                    let v = lit.unsigned_abs() as usize;
                    if assign[v].is_none() {
                        if lit > 0 { pos[v] = true; } else { neg[v] = true; }
                    }
                }
            }
            for v in 1..=num_vars {
                if assign[v].is_none() {
                    if pos[v] && !neg[v] {
                        assign[v] = Some(true);
                        trail.push(v);
                        changed = true;
                    } else if neg[v] && !pos[v] {
                        assign[v] = Some(false);
                        trail.push(v);
                        changed = true;
                    }
                }
            }
        }
    }
    // 3. Choose variable from shortest unsatisfied clause (MOM-like heuristic)
    let mut best_len = usize::MAX;
    let mut pick = 0usize;
    for c in clauses {
        let mut sat = false;
        let mut un = 0usize;
        let mut first = 0usize;
        for &lit in c {
            let v = lit.unsigned_abs() as usize;
            match assign[v] {
                Some(val) if (if lit > 0 { val } else { !val }) => { sat = true; break; }
                None => {
                    if un == 0 { first = v; }
                    un += 1;
                }
                _ => {}
            }
        }
        if !sat && un > 0 && un < best_len {
            best_len = un;
            pick = first;
        }
    }
    if pick == 0 {
        return true;
    }
    for val in [true, false] {
        assign[pick] = Some(val);
        if dpll_rec(clauses, assign, num_vars) {
            return true;
        }
    }
    assign[pick] = None;
    for v in trail {
        assign[v] = None;
    }
    false
}

pub fn check_sat(p: &Prop) -> SatResult {
    let cnf = tseitin_cnf(p);
    match dpll_solve_cnf(&cnf) {
        Some(vals) => {
            let mut model = BTreeMap::new();
            for i in 0..cnf.original_vars {
                model.insert(cnf.var_names[i].clone(), vals[i + 1]);
            }
            SatResult::Sat(model)
        }
        None => SatResult::Unsat,
    }
}

pub fn is_tautology(p: &Prop) -> bool {
    matches!(check_sat(&Prop::not(p.clone())), SatResult::Unsat)
}

pub fn is_contradiction(p: &Prop) -> bool {
    matches!(check_sat(p), SatResult::Unsat)
}

pub fn is_equivalent(a: &Prop, b: &Prop) -> bool {
    is_tautology(&Prop::iff(a.clone(), b.clone()))
}

/// Enumerate up to `limit` distinct satisfying models over original variables.
pub fn enumerate_models(p: &Prop, limit: usize) -> Vec<BTreeMap<String, bool>> {
    let mut cnf = tseitin_cnf(p);
    let mut models = Vec::new();
    for _ in 0..limit {
        match dpll_solve_cnf(&cnf) {
            Some(vals) => {
                let mut model = BTreeMap::new();
                let mut blocking = Vec::with_capacity(cnf.original_vars);
                for i in 0..cnf.original_vars {
                    let v = vals[i + 1];
                    model.insert(cnf.var_names[i].clone(), v);
                    blocking.push(if v { -((i + 1) as i32) } else { (i + 1) as i32 });
                }
                models.push(model);
                if blocking.is_empty() {
                    break;
                }
                cnf.clauses.push(blocking);
            }
            None => break,
        }
    }
    models
}

// ───────────────────── Propositional Formula Parser ──────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    LParen, RParen, Not, And, Or, Xor, Imp, Iff, True, False, Ident(String),
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let cs: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() { i += 1; continue; }
        match c {
            '(' => { out.push(Tok::LParen); i += 1; }
            ')' => { out.push(Tok::RParen); i += 1; }
            '!' | '~' | '¬' => { out.push(Tok::Not); i += 1; }
            '∧' => { out.push(Tok::And); i += 1; }
            '∨' => { out.push(Tok::Or); i += 1; }
            '⊕' | '^' => { out.push(Tok::Xor); i += 1; }
            '&' => {
                if i + 1 < cs.len() && cs[i + 1] == '&' { i += 2; } else { i += 1; }
                out.push(Tok::And);
            }
            '|' => {
                if i + 1 < cs.len() && cs[i + 1] == '|' { i += 2; } else { i += 1; }
                out.push(Tok::Or);
            }
            '-' if i + 1 < cs.len() && cs[i + 1] == '>' => { out.push(Tok::Imp); i += 2; }
            '=' if i + 1 < cs.len() && cs[i + 1] == '>' => { out.push(Tok::Imp); i += 2; }
            '<' if i + 2 < cs.len() && cs[i + 1] == '-' && cs[i + 2] == '>' => { out.push(Tok::Iff); i += 3; }
            '<' if i + 2 < cs.len() && cs[i + 1] == '=' && cs[i + 2] == '>' => { out.push(Tok::Iff); i += 3; }
            '1' => { out.push(Tok::True); i += 1; }
            '0' => { out.push(Tok::False); i += 1; }
            _ if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < cs.len() && (cs[i].is_ascii_alphanumeric() || cs[i] == '_') { i += 1; }
                let s: String = cs[start..i].iter().collect();
                match s.to_ascii_lowercase().as_str() {
                    "true" => out.push(Tok::True),
                    "false" => out.push(Tok::False),
                    "not" => out.push(Tok::Not),
                    "and" => out.push(Tok::And),
                    "or" => out.push(Tok::Or),
                    "xor" => out.push(Tok::Xor),
                    "imp" | "implies" => out.push(Tok::Imp),
                    "iff" => out.push(Tok::Iff),
                    _ => out.push(Tok::Ident(s)),
                }
            }
            _ => return Err(format!("unexpected character '{}' in propositional formula", c)),
        }
    }
    Ok(out)
}

struct Parser { toks: Vec<Tok>, pos: usize }
impl Parser {
    fn peek(&self) -> Option<&Tok> { self.toks.get(self.pos) }
    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() { self.pos += 1; }
        t
    }
    fn parse_iff(&mut self) -> Result<Prop, String> {
        let mut lhs = self.parse_imp()?;
        while matches!(self.peek(), Some(Tok::Iff)) {
            self.bump();
            lhs = Prop::iff(lhs, self.parse_imp()?);
        }
        Ok(lhs)
    }
    fn parse_imp(&mut self) -> Result<Prop, String> {
        let lhs = self.parse_or()?;
        if matches!(self.peek(), Some(Tok::Imp)) {
            self.bump();
            return Ok(Prop::implies(lhs, self.parse_imp()?));
        }
        Ok(lhs)
    }
    fn parse_or(&mut self) -> Result<Prop, String> {
        let mut lhs = self.parse_xor()?;
        while matches!(self.peek(), Some(Tok::Or)) {
            self.bump();
            lhs = Prop::or(lhs, self.parse_xor()?);
        }
        Ok(lhs)
    }
    fn parse_xor(&mut self) -> Result<Prop, String> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Tok::Xor)) {
            self.bump();
            lhs = Prop::xor(lhs, self.parse_and()?);
        }
        Ok(lhs)
    }
    fn parse_and(&mut self) -> Result<Prop, String> {
        let mut lhs = self.parse_unary()?;
        while matches!(self.peek(), Some(Tok::And)) {
            self.bump();
            lhs = Prop::and(lhs, self.parse_unary()?);
        }
        Ok(lhs)
    }
    fn parse_unary(&mut self) -> Result<Prop, String> {
        if matches!(self.peek(), Some(Tok::Not)) {
            self.bump();
            return Ok(Prop::not(self.parse_unary()?));
        }
        match self.bump() {
            Some(Tok::True) => Ok(Prop::Const(true)),
            Some(Tok::False) => Ok(Prop::Const(false)),
            Some(Tok::Ident(s)) => Ok(Prop::Var(s)),
            Some(Tok::LParen) => {
                let inner = self.parse_iff()?;
                if !matches!(self.bump(), Some(Tok::RParen)) {
                    return Err("expected ')'".into());
                }
                Ok(inner)
            }
            other => Err(format!("unexpected token {:?} in formula", other)),
        }
    }
}

pub fn parse_prop(src: &str) -> Result<Prop, String> {
    let toks = tokenize(src)?;
    if toks.is_empty() {
        return Err("empty propositional formula".into());
    }
    let mut p = Parser { toks, pos: 0 };
    let res = p.parse_iff()?;
    if p.pos != p.toks.len() {
        return Err(format!("trailing token {:?}", p.toks[p.pos]));
    }
    Ok(res)
}
