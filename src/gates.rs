//! ALEPH Unified Fail-Closed Verification Gate (`ValidationGate`).
//!
//! Single entry point combining:
//! - Type, unit, refinement, and formal proof checks (`crate::types::verify_program`)
//! - Static transitive purity enforcement (`crate::effects::check_require_pure`, `E218`)
//! - Capability ceiling and provider checks (`crate::aes::analyze_capabilities`, `C001`/`C002`)
//! - Optional ownership/borrow/region/linear memory safety (`crate::asme::analyze_program`, `S001..S009`)
//! - Optional strict lint warnings (`crate::dx::lint_program`, `L001..L007`)
//!
//! Fails closed on parse errors, type/effect/cap/memory errors, refuted proofs, and
//! unproved proofs unless `policy.allow_unproved` is explicitly set.

use crate::aes::{analyze_capabilities, Cap};
use crate::asme::analyze_program;
use crate::ast::Program;
use crate::dx::lint_program;
use crate::effects::check_require_pure;
use crate::json::Json;
use crate::parser::parse;
use crate::span::{Diagnostic, Severity};
use crate::types::verify_program;
use std::collections::BTreeSet;

/// Policy controlling which checks run and whether unproved obligations or warnings fail closed.
#[derive(Debug, Clone, Default)]
pub struct GatePolicy {
    pub allow_unproved: bool,
    pub require_pure: Vec<String>,
    pub allow_caps: Option<BTreeSet<Cap>>,
    pub provided_caps: Option<BTreeSet<Cap>>,
    pub enforce_asme: bool,
    pub enforce_lint_strict: bool,
}

/// Consolidated verdict produced by [`evaluate_source`] or [`evaluate_program`].
#[derive(Debug, Clone)]
pub struct GateVerdict {
    pub ok: bool,
    pub types_ok: bool,
    pub effects_ok: bool,
    pub caps_ok: bool,
    pub memory_ok: bool,
    pub proofs_ok: bool,
    pub proved: usize,
    pub refuted: usize,
    pub unproved: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

impl GateVerdict {
    pub fn to_json(&self) -> Json {
        let diags: Vec<Json> = self
            .diagnostics
            .iter()
            .map(|d| {
                Json::obj(vec![
                    ("severity", Json::s(format!("{:?}", d.severity))),
                    ("code", Json::s(d.code)),
                    ("line", Json::Num(d.span.line as f64)),
                    ("col", Json::Num(d.span.col as f64)),
                    ("span", Json::s(d.span.to_string())),
                    ("message", Json::s(&d.message)),
                    (
                        "hint",
                        d.hint.as_deref().map(Json::s).unwrap_or(Json::Null),
                    ),
                ])
            })
            .collect();
        Json::obj(vec![
            ("ok", Json::Bool(self.ok)),
            ("types_ok", Json::Bool(self.types_ok)),
            ("effects_ok", Json::Bool(self.effects_ok)),
            ("caps_ok", Json::Bool(self.caps_ok)),
            ("memory_ok", Json::Bool(self.memory_ok)),
            ("proofs_ok", Json::Bool(self.proofs_ok)),
            ("proved", Json::Num(self.proved as f64)),
            ("refuted", Json::Num(self.refuted as f64)),
            ("unproved", Json::Num(self.unproved as f64)),
            ("error_count", Json::Num(self.error_count as f64)),
            ("warning_count", Json::Num(self.warning_count as f64)),
            ("diagnostics", Json::Arr(diags)),
        ])
    }
}

/// Evaluate an already-parsed [`Program`] against `policy` with fail-closed defaults.
pub fn evaluate_program(prog: &Program, policy: &GatePolicy) -> GateVerdict {
    let mut diagnostics = Vec::new();

    // 1. Type, unit, refinement, and proof obligations.
    let vrep = verify_program(prog);
    let proved = vrep.proved_count();
    let refuted = vrep.refuted_count();
    let unproved = vrep.unproved_count();
    let types_ok = !vrep.diagnostics.iter().any(|d| d.severity == Severity::Error);
    let proofs_ok = refuted == 0 && (policy.allow_unproved || unproved == 0);
    diagnostics.extend(vrep.diagnostics);

    // 2. Transitive purity enforcement (E218).
    let effects_ok = if policy.require_pure.is_empty() {
        true
    } else {
        let pure_diags = check_require_pure(prog, &policy.require_pure);
        let ok = !pure_diags.iter().any(|d| d.severity == Severity::Error);
        diagnostics.extend(pure_diags);
        ok
    };

    // 3. Capability ceiling and provider analysis (C001 / C002).
    let aes_rep = analyze_capabilities(
        prog,
        policy.allow_caps.as_ref(),
        policy.provided_caps.as_ref(),
    );
    let caps_ok = !aes_rep.has_errors();
    diagnostics.extend(aes_rep.diagnostics);

    // 4. Optional ASME ownership/borrow/region/linear memory safety (S001..S009).
    let memory_ok = if policy.enforce_asme {
        let asme_rep = analyze_program(prog);
        let ok = !asme_rep.has_errors();
        diagnostics.extend(asme_rep.diagnostics);
        ok
    } else {
        true
    };

    // 5. Optional strict static lint checks (L001..L007).
    if policy.enforce_lint_strict {
        let lint_diags = lint_program(prog);
        diagnostics.extend(lint_diags);
    }

    let error_count = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warning_count = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    let lint_ok = !policy.enforce_lint_strict || warning_count == 0;
    let ok = types_ok && effects_ok && caps_ok && memory_ok && proofs_ok && error_count == 0 && lint_ok;

    GateVerdict {
        ok,
        types_ok,
        effects_ok,
        caps_ok,
        memory_ok,
        proofs_ok,
        proved,
        refuted,
        unproved,
        error_count,
        warning_count,
        diagnostics,
    }
}

/// Parse `src` and run the unified fail-closed verification gate under `policy`.
pub fn evaluate_source(src: &str, policy: &GatePolicy) -> Result<GateVerdict, String> {
    let prog = parse(src).map_err(|d| d.to_string())?;
    Ok(evaluate_program(&prog, policy))
}
