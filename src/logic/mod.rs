//! ALEPH Phase 2 — Modular Logic & Reasoning Engine (zero external deps).
//! Connects Boolean/Propositional SAT (Tseitin + DPLL), First-Order Logic
//! (Robinson unification, Horn/Datalog forward chaining, contradiction detection,
//! AC-3 CSP, STLC type logic), Finite-Trace LTL & Kripke Modal Logic, and a
//! DPLL(T)-style Math<->Logic Bridge directly into `crate::math` and `crate::prover`.

pub mod bridge;
pub mod fol;
pub mod propositional;
pub mod temporal_modal;

pub fn engine_domains() -> &'static [(&'static str, &'static str)] {
    &[
        ("propositional", "Prop AST, Parser, NNF/CNF/Tseitin, DPLL SAT solver (unit prop + pure literal), tautology/contradiction/equivalence"),
        ("fol", "FOL Terms/Atoms, Robinson Unification (occurs check), Horn/Datalog forward-chaining w/ proof trace & contradiction, AC-3+MRV CSP, STLC Type Logic"),
        ("temporal_modal", "Finite-trace LTL (X, F, G, U, R), Kripke Modal Logic (Box/Diamond) & frame property checks (T/B/S4/S5)"),
        ("bridge", "DPLL(T)-lite Math<->Logic bridge: arithmetic atoms, quantified domain verification via prover, SMT-style consistency check"),
    ]
}
