//! ALEPH v0.9 P1 — Capability-Gated Tool Registry & Audit Log (isolated in Layer 6).
//!
//! Enforces least-privilege defaults:
//! - Every tool declares its JSON Schema 2020-12 `inputSchema`, effect tags, risk level,
//!   and whether explicit host consent is required.
//! - Default proposal mode is **dry-run** (`executed: false`).
//! - Real host dispatch (`dispatch_with_policy`) invokes an injected adapter callback ONLY
//!   after passing: (1) tool registration check, (2) JSON Schema 2020-12 validation,
//!   (3) explicit `allow_tools` allow-list, (4) `allow_effects` subset ceiling, and
//!   (5) explicit `consent_granted` when `requires_consent` is true.
//! - Every proposal and dispatch decision is appended to an in-memory audit log recording
//!   the SHA-256 of canonical arguments (never raw secret payloads).

use crate::ai_runtime::validate_schema;
use crate::json::Json;
use crate::math::applied::sha256_hex;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

impl RiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            RiskLevel::Low => "low",
            RiskLevel::Medium => "medium",
            RiskLevel::High => "high",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Json,
    pub declared_effects: Vec<String>,
    pub risk: RiskLevel,
    pub requires_consent: bool,
}

#[derive(Debug, Clone)]
pub struct DispatchPolicy {
    pub dry_run: bool,
    pub allow_effects: BTreeSet<String>,
    pub allow_tools: Option<BTreeSet<String>>, // None = deny all execution unless explicit dry_run
    pub consent_granted: BTreeSet<String>,
}

impl Default for DispatchPolicy {
    fn default() -> Self {
        let mut pure = BTreeSet::new();
        pure.insert("pure".into());
        Self {
            dry_run: true,
            allow_effects: pure,
            allow_tools: None,
            consent_granted: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub seq: u64,
    pub tool: String,
    pub args_sha256: String,
    pub decision: String, // "DRY_RUN_OK" | "EXECUTED" | "DENIED:<reason>"
    pub executed: bool,
}

pub struct ToolRegistry {
    specs: Vec<ToolSpec>,
    audit_log: Vec<AuditEntry>,
    next_seq: u64,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self { specs: Vec::new(), audit_log: Vec::new(), next_seq: 1 }
    }

    pub fn register(&mut self, spec: ToolSpec) -> Result<(), String> {
        if spec.name.is_empty()
            || spec.name.len() > 64
            || !spec.name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(format!("invalid tool name '{}'", spec.name));
        }
        if self.specs.iter().any(|s| s.name == spec.name) {
            return Err(format!("duplicate tool registration '{}'", spec.name));
        }
        self.specs.push(spec);
        Ok(())
    }

    pub fn audit_log(&self) -> &[AuditEntry] {
        &self.audit_log
    }

    fn record(&mut self, tool: &str, args_sha: String, decision: String, executed: bool) {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.audit_log.push(AuditEntry {
            seq,
            tool: tool.to_string(),
            args_sha256: args_sha,
            decision,
            executed,
        });
    }

    /// Validate and propose (or execute via explicit host adapter callback) a tool call.
    pub fn dispatch_with_policy<F>(
        &mut self,
        tool: &str,
        args: &Json,
        policy: &DispatchPolicy,
        adapter: F,
    ) -> Result<Json, String>
    where
        F: FnOnce(&str, &Json) -> Result<Json, String>,
    {
        let args_sha = sha256_hex(args.stringify().as_bytes());
        let Some(spec) = self.specs.iter().find(|s| s.name == tool).cloned() else {
            self.record(tool, args_sha, "DENIED:unknown_tool".into(), false);
            return Err(format!("unknown tool '{}'", tool));
        };
        if let Err(e) = validate_schema(args, &spec.input_schema) {
            self.record(tool, args_sha, "DENIED:schema_invalid".into(), false);
            return Err(format!("schema validation failed for '{}': {}", tool, e));
        }
        for eff in &spec.declared_effects {
            if eff != "pure" && !policy.allow_effects.contains(eff) {
                let reason = format!("effect '{}' exceeds policy ceiling", eff);
                self.record(tool, args_sha, format!("DENIED:effect_{}", eff), false);
                return Err(format!("denied '{}': {}", tool, reason));
            }
        }
        if policy.dry_run {
            self.record(tool, args_sha.clone(), "DRY_RUN_OK".into(), false);
            return Ok(Json::obj(vec![
                ("tool", Json::s(tool)),
                ("validated", Json::Bool(true)),
                ("executed", Json::Bool(false)),
                ("dry_run", Json::Bool(true)),
                ("risk", Json::s(spec.risk.as_str())),
                ("requires_consent", Json::Bool(spec.requires_consent)),
                ("args_sha256", Json::s(args_sha)),
            ]));
        }
        match &policy.allow_tools {
            Some(allowed) if allowed.contains(tool) => {}
            _ => {
                self.record(tool, args_sha, "DENIED:not_allowlisted".into(), false);
                return Err(format!("denied '{}': tool not in policy allow_tools", tool));
            }
        }
        if spec.requires_consent && !policy.consent_granted.contains(tool) {
            self.record(tool, args_sha, "DENIED:consent_required".into(), false);
            return Err(format!("denied '{}': explicit host consent required", tool));
        }
        let result = adapter(tool, args)?;
        self.record(tool, args_sha.clone(), "EXECUTED".into(), true);
        Ok(Json::obj(vec![
            ("tool", Json::s(tool)),
            ("validated", Json::Bool(true)),
            ("executed", Json::Bool(true)),
            ("dry_run", Json::Bool(false)),
            ("args_sha256", Json::s(args_sha)),
            ("result", result),
        ]))
    }
}
