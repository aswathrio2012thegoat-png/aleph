//! ALEPH Trust & Proof Layer — `@ALEPH-CERT-2` Canonical Certificates.
//!
//! Replaces `|`-delimited framing in `@ALEPH-CERT-1` (kept intact in `crate::prover_ext`)
//! with unambiguous binary length-prefixed, field-tagged canonical framing hashed with
//! SHA-256 and optional RFC 2104 HMAC-SHA256 authentication against a pinned key ring.
//!
//! Security invariants:
//! - Independent recomputation from `source`: re-parses, lowers `@IR1`, re-runs `effects`,
//!   `types::verify_program`, and `printer::pack_ai`, and asserts exact match on every
//!   bound artifact, proof obligation, and count (fails closed on any mismatch).
//! - Clear honesty separation between integrity (SHA-256) and authenticity (HMAC-SHA256):
//!   an unknown `key_id` yields `INTEGRITY_VALID_IDENTITY_UNTRUSTED`, never trusted.
//! - Rejects duplicate JSON keys, non-integer counts, compiler-version mismatches,
//!   malformed hex, and bundle-policy failures (`refuted > 0`, `unproved > 0`, `diagnostics > 0`).
//! - Strictly downward dependencies only (zero imports from `mcp`, `repl_lsp`, `agent`, `vm`).

use crate::effects::{check_require_pure, effects_to_json};
use crate::ir::{emit_compact, lower_program};
use crate::json::{parse_json, Json};
use crate::math::applied::{hmac_sha256, sha256_hex};
use crate::parser::parse;
use crate::printer::pack_ai;
use crate::prover::{ProofRecord, ProofStatus};
use crate::types::verify_program;
use std::collections::{BTreeMap, BTreeSet};

pub const CERT_V2_FORMAT: &str = "ALEPH-CERT-2";
pub const COMPILER_VERSION: &str = env!("CARGO_PKG_VERSION");

const SIG_ALG_HMAC_SHA256: &str = "hmac-sha256";
const SIG_DOMAIN_SEP: &[u8] = b"ALEPH-CERT-2-HMAC-SHA256\x00";

/// Options bound canonically into an `@ALEPH-CERT-2` certificate.
#[derive(Debug, Clone)]
pub struct CertOptions {
    pub opt_level: String,
    pub target: String,
    pub require_pure: Vec<String>,
    pub allow_unproved: bool,
    pub extra_options: BTreeMap<String, String>,
    pub hmac_key_id: Option<String>,
    pub hmac_key: Option<Vec<u8>>,
}

impl Default for CertOptions {
    fn default() -> Self {
        Self {
            opt_level: "default".into(),
            target: "vm".into(),
            require_pure: Vec::new(),
            allow_unproved: false,
            extra_options: BTreeMap::new(),
            hmac_key_id: None,
            hmac_key: None,
        }
    }
}

/// Trust classification separating SHA-256 integrity from pinned-key authenticity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertTrustStatus {
    /// Integrity (SHA-256 + full recomputation) AND pinned HMAC-SHA256 signature verified.
    TrustedSignatureValid,
    /// Integrity (SHA-256 + full recomputation) verified; certificate is unsigned.
    IntegrityOnlyUnsigned,
    /// Integrity (SHA-256 + full recomputation) verified; signer `key_id` is NOT in pinned key ring.
    IntegrityValidIdentityUntrusted,
    /// Verification failed (tampering, recomputation mismatch, invalid signature, or policy failure).
    Invalid,
}

impl CertTrustStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            CertTrustStatus::TrustedSignatureValid => "TRUSTED_SIGNATURE_VALID",
            CertTrustStatus::IntegrityOnlyUnsigned => "INTEGRITY_ONLY_UNSIGNED",
            CertTrustStatus::IntegrityValidIdentityUntrusted => "INTEGRITY_VALID_IDENTITY_UNTRUSTED",
            CertTrustStatus::Invalid => "INVALID",
        }
    }
}

/// Outcome of verifying an `@ALEPH-CERT-2` certificate.
#[derive(Debug, Clone)]
pub struct CertVerifyResult {
    pub valid: bool,
    pub integrity_ok: bool,
    pub identity_trusted: bool,
    pub status: CertTrustStatus,
    pub format_id: String,
    pub bundle_sha256: String,
    pub key_id: Option<String>,
    pub proved: usize,
    pub refuted: usize,
    pub unproved: usize,
    pub diagnostics: usize,
    pub errors: Vec<String>,
}

impl CertVerifyResult {
    fn invalid(format_id: impl Into<String>, err: impl Into<String>) -> Self {
        Self {
            valid: false,
            integrity_ok: false,
            identity_trusted: false,
            status: CertTrustStatus::Invalid,
            format_id: format_id.into(),
            bundle_sha256: String::new(),
            key_id: None,
            proved: 0,
            refuted: 0,
            unproved: 0,
            diagnostics: 0,
            errors: vec![err.into()],
        }
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("valid", Json::Bool(self.valid)),
            ("integrity_ok", Json::Bool(self.integrity_ok)),
            ("identity_trusted", Json::Bool(self.identity_trusted)),
            ("status", Json::s(self.status.as_str())),
            ("format_id", Json::s(&self.format_id)),
            ("bundle_sha256", Json::s(&self.bundle_sha256)),
            (
                "key_id",
                self.key_id.as_deref().map(Json::s).unwrap_or(Json::Null),
            ),
            ("proved", Json::Num(self.proved as f64)),
            ("refuted", Json::Num(self.refuted as f64)),
            ("unproved", Json::Num(self.unproved as f64)),
            ("diagnostics", Json::Num(self.diagnostics as f64)),
            (
                "errors",
                Json::Arr(self.errors.iter().map(|e| Json::s(e)).collect()),
            ),
        ])
    }
}

/// Binary length-prefixed, field-tagged canonical encoder: `tag(u8) || len(u64_be) || payload`.
struct CanonicalFrame {
    buf: Vec<u8>,
}

impl CanonicalFrame {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(512),
        }
    }

    fn bytes(&mut self, tag: u8, data: &[u8]) {
        self.buf.push(tag);
        self.buf.extend_from_slice(&(data.len() as u64).to_be_bytes());
        self.buf.extend_from_slice(data);
    }

    fn str(&mut self, tag: u8, s: &str) {
        self.bytes(tag, s.as_bytes());
    }

    fn u64(&mut self, tag: u8, v: u64) {
        self.buf.push(tag);
        self.buf.extend_from_slice(&8u64.to_be_bytes());
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn finish(&self) -> &[u8] {
        &self.buf
    }
}

#[derive(Debug, Clone)]
struct ObligationRec {
    label: String,
    kind: String,
    method: String,
    status: String,
    span: String,
    detail: String,
    entry_sha256: String,
}

#[derive(Debug, Clone)]
struct ComputedBundle {
    compiler_options: BTreeMap<String, String>,
    source_sha256: String,
    ir1_compact: String,
    alc1_packed: String,
    effects_json: Json,
    effects_canonical: String,
    obligations: Vec<ObligationRec>,
    proved: usize,
    refuted: usize,
    unproved: usize,
    diagnostics: usize,
    frame_bytes: Vec<u8>,
    bundle_sha256: String,
}

fn status_str(st: ProofStatus) -> &'static str {
    match st {
        ProofStatus::Proved => "PROVED",
        ProofStatus::Refuted => "REFUTED",
        ProofStatus::Unproved => "UNPROVED",
    }
}

fn obligation_kind(label: &str) -> &'static str {
    let low = label.trim().to_ascii_lowercase();
    if low.starts_with("pre ") || low.contains(" precondition") {
        "pre"
    } else if low.starts_with("post ") || low.contains(" postcondition") {
        "post"
    } else if low.starts_with("assert") {
        "assert"
    } else if low.starts_with("inv") || low.contains("invariant") {
        "invariant"
    } else if low.starts_with("div") || low.contains("divide") {
        "div_zero"
    } else if low.starts_with("prove ") || low.starts_with("theorem ") {
        "theorem"
    } else if low.starts_with("totality") || low.starts_with("decreases") {
        "termination"
    } else if low.starts_with("linearity") {
        "linearity"
    } else if low.starts_with("hole ") {
        "hole"
    } else if low.contains("refinement") || low.starts_with("let ") {
        "refinement"
    } else if low.starts_with("state ") {
        "state_init"
    } else if low.contains("bound") || low.contains("index") {
        "bounds"
    } else {
        "obligation"
    }
}

fn canonical_pure_list(raw: &[String]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for item in raw {
        for part in item.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                set.insert(trimmed.to_string());
            }
        }
    }
    set.into_iter().collect()
}

fn is_reserved_option_key(k: &str) -> bool {
    matches!(
        k,
        "allow_unproved" | "opt_level" | "require_pure" | "target"
    )
}

fn build_canonical_options(opts: &CertOptions) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for (k, v) in &opts.extra_options {
        if is_reserved_option_key(k) {
            return Err(format!(
                "extra_options cannot override reserved compiler option '{}'",
                k
            ));
        }
        map.insert(k.clone(), v.clone());
    }
    let pure = canonical_pure_list(&opts.require_pure);
    map.insert(
        "allow_unproved".into(),
        if opts.allow_unproved { "true" } else { "false" }.into(),
    );
    map.insert("opt_level".into(), opts.opt_level.clone());
    map.insert("require_pure".into(), pure.join(","));
    map.insert("target".into(), opts.target.clone());
    Ok(map)
}

fn hash_obligation_entry(
    source_sha256: &str,
    idx: usize,
    label: &str,
    kind: &str,
    method: &str,
    status: &str,
    span: &str,
    detail: &str,
) -> String {
    let mut f = CanonicalFrame::new();
    f.str(0x01, CERT_V2_FORMAT);
    f.str(0x06, source_sha256);
    f.u64(0x10, idx as u64);
    f.str(0x11, label);
    f.str(0x12, kind);
    f.str(0x13, method);
    f.str(0x14, status);
    f.str(0x15, span);
    f.str(0x16, detail);
    sha256_hex(f.finish())
}

fn build_obligation_record(source_sha256: &str, idx: usize, p: &ProofRecord) -> ObligationRec {
    let kind = obligation_kind(&p.label).to_string();
    let method = p.method.to_string();
    let status = status_str(p.status).to_string();
    let span = p.span.to_string();
    let entry_sha256 = hash_obligation_entry(
        source_sha256,
        idx,
        &p.label,
        &kind,
        &method,
        &status,
        &span,
        &p.detail,
    );
    ObligationRec {
        label: p.label.clone(),
        kind,
        method,
        status,
        span,
        detail: p.detail.clone(),
        entry_sha256,
    }
}

fn compute_bundle(
    src: &str,
    compiler_version: &str,
    compiler_options: &BTreeMap<String, String>,
) -> Result<ComputedBundle, String> {
    let prog = parse(src).map_err(|d| format!("parse failed: {}", d))?;
    let source_sha256 = sha256_hex(src.as_bytes());
    let ir_prog = lower_program(&prog);
    let ir1_compact = emit_compact(&ir_prog);
    let alc1_packed = pack_ai(&prog);
    let effects_json = effects_to_json(&prog);
    let effects_canonical = effects_json.stringify();

    let vrep = verify_program(&prog);
    let require_pure = compiler_options
        .get("require_pure")
        .map(|s| canonical_pure_list(std::slice::from_ref(s)))
        .unwrap_or_default();
    let pure_diags = if require_pure.is_empty() {
        Vec::new()
    } else {
        check_require_pure(&prog, &require_pure)
    };

    let obligations: Vec<ObligationRec> = vrep
        .proofs
        .iter()
        .enumerate()
        .map(|(idx, p)| build_obligation_record(&source_sha256, idx, p))
        .collect();
    let proved = vrep.proved_count();
    let refuted = vrep.refuted_count();
    let unproved = vrep.unproved_count();
    let diagnostics = vrep.diagnostics.len() + pure_diags.len();

    let mut frame = CanonicalFrame::new();
    frame.str(0x01, CERT_V2_FORMAT);
    frame.str(0x02, compiler_version);
    frame.u64(0x03, compiler_options.len() as u64);
    for (k, v) in compiler_options {
        frame.str(0x04, k);
        frame.str(0x05, v);
    }
    frame.str(0x06, &source_sha256);
    frame.bytes(0x07, src.as_bytes());
    frame.bytes(0x08, ir1_compact.as_bytes());
    frame.bytes(0x09, alc1_packed.as_bytes());
    frame.bytes(0x0A, effects_canonical.as_bytes());
    frame.u64(0x0B, obligations.len() as u64);
    for (idx, ob) in obligations.iter().enumerate() {
        frame.u64(0x10, idx as u64);
        frame.str(0x11, &ob.label);
        frame.str(0x12, &ob.kind);
        frame.str(0x13, &ob.method);
        frame.str(0x14, &ob.status);
        frame.str(0x15, &ob.span);
        frame.str(0x16, &ob.detail);
    }
    frame.u64(0x20, proved as u64);
    frame.u64(0x21, refuted as u64);
    frame.u64(0x22, unproved as u64);
    frame.u64(0x23, diagnostics as u64);

    let frame_bytes = frame.finish().to_vec();
    let bundle_sha256 = sha256_hex(&frame_bytes);
    Ok(ComputedBundle {
        compiler_options: compiler_options.clone(),
        source_sha256,
        ir1_compact,
        alc1_packed,
        effects_json,
        effects_canonical,
        obligations,
        proved,
        refuted,
        unproved,
        diagnostics,
        frame_bytes,
        bundle_sha256,
    })
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn hex_to_bytes(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bs = s.as_bytes();
    let mut i = 0;
    while i < bs.len() {
        let hi = hex_nibble(bs[i])?;
        let lo = hex_nibble(bs[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn sign_frame_hmac(key: &[u8], frame_bytes: &[u8]) -> [u8; 32] {
    let mut msg = Vec::with_capacity(SIG_DOMAIN_SEP.len() + frame_bytes.len());
    msg.extend_from_slice(SIG_DOMAIN_SEP);
    msg.extend_from_slice(frame_bytes);
    hmac_sha256(key, &msg)
}

fn ensure_no_duplicate_keys(j: &Json) -> Result<(), String> {
    match j {
        Json::Obj(entries) => {
            let mut seen = BTreeSet::new();
            for (k, v) in entries {
                if !seen.insert(k.as_str()) {
                    return Err(format!("duplicate JSON key '{}' rejected", k));
                }
                ensure_no_duplicate_keys(v)?;
            }
            Ok(())
        }
        Json::Arr(xs) => {
            for x in xs {
                ensure_no_duplicate_keys(x)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn as_exact_usize(j: &Json) -> Option<usize> {
    let n = j.as_f64()?;
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > 9_007_199_254_740_991.0 {
        return None;
    }
    Some(n as usize)
}

/// Emit a canonical `@ALEPH-CERT-2` proof certificate JSON for `src`.
///
/// Uses unambiguous binary length-prefixed field-tagged SHA-256 framing over every
/// bound field (`format_id`, `compiler_version`, sorted `compiler_options`, `source_sha256`,
/// `source_bytes`, `ir1`, `alc1`, `effects`, every obligation, and exact counts).
/// Optionally attaches an RFC 2104 HMAC-SHA256 signature when both `hmac_key_id` and
/// `hmac_key` are supplied in `opts`.
pub fn emit_cert_v2(src: &str, opts: &CertOptions) -> Result<Json, String> {
    let compiler_options = build_canonical_options(opts)?;
    let bundle = compute_bundle(src, COMPILER_VERSION, &compiler_options)?;

    let sig_json = match (&opts.hmac_key_id, &opts.hmac_key) {
        (Some(kid), Some(key)) => {
            if kid.trim().is_empty() {
                return Err("hmac_key_id must not be empty".into());
            }
            if key.is_empty() {
                return Err("hmac_key must not be empty".into());
            }
            let mac = sign_frame_hmac(key, &bundle.frame_bytes);
            Some(Json::obj(vec![
                ("alg", Json::s(SIG_ALG_HMAC_SHA256)),
                ("key_id", Json::s(kid)),
                ("sig_hex", Json::s(bytes_to_hex(&mac))),
            ]))
        }
        (None, None) => None,
        _ => {
            return Err("both hmac_key_id and hmac_key must be set together to sign cert v2".into());
        }
    };

    let opt_entries: Vec<(String, Json)> = bundle
        .compiler_options
        .iter()
        .map(|(k, v)| (k.clone(), Json::s(v)))
        .collect();

    let obligations_json: Vec<Json> = bundle
        .obligations
        .iter()
        .enumerate()
        .map(|(idx, ob)| {
            Json::obj(vec![
                ("id", Json::Num(idx as f64)),
                ("label", Json::s(&ob.label)),
                ("kind", Json::s(&ob.kind)),
                ("method", Json::s(&ob.method)),
                ("status", Json::s(&ob.status)),
                ("span", Json::s(&ob.span)),
                ("detail", Json::s(&ob.detail)),
                ("entry_sha256", Json::s(&ob.entry_sha256)),
            ])
        })
        .collect();

    let mut fields = vec![
        ("format_id", Json::s(CERT_V2_FORMAT)),
        ("compiler_version", Json::s(COMPILER_VERSION)),
        ("compiler_options", Json::Obj(opt_entries)),
        ("source_sha256", Json::s(&bundle.source_sha256)),
        ("source", Json::s(src)),
        ("ir1", Json::s(&bundle.ir1_compact)),
        ("alc1", Json::s(&bundle.alc1_packed)),
        ("effects", bundle.effects_json),
        ("obligations", Json::Arr(obligations_json)),
        (
            "counts",
            Json::obj(vec![
                ("proved", Json::Num(bundle.proved as f64)),
                ("refuted", Json::Num(bundle.refuted as f64)),
                ("unproved", Json::Num(bundle.unproved as f64)),
                ("diagnostics", Json::Num(bundle.diagnostics as f64)),
            ]),
        ),
        ("bundle_sha256", Json::s(&bundle.bundle_sha256)),
        ("integrity_mode", Json::s("sha256-length-prefixed")),
        (
            "authenticity",
            Json::s(if sig_json.is_some() {
                SIG_ALG_HMAC_SHA256
            } else {
                "unsigned"
            }),
        ),
    ];
    if let Some(sig) = sig_json {
        fields.push(("signature", sig));
    }
    Ok(Json::obj(fields))
}

/// Independently verify an `@ALEPH-CERT-2` certificate JSON against its embedded source
/// (and optional `expected_src`), recomputing `@IR1`, `@ALC1`, `effects`, proof obligations,
/// and counts from scratch.
///
/// Fails closed on any structural, hash, recomputation, signature, or policy mismatch.
/// An unknown HMAC `key_id` reports `INTEGRITY_VALID_IDENTITY_UNTRUSTED` with
/// `identity_trusted = false` (never claiming trusted identity).
pub fn verify_cert_v2(
    cert_json: &str,
    expected_src: Option<&str>,
    trusted_hmac_keys: &BTreeMap<String, Vec<u8>>,
) -> CertVerifyResult {
    verify_cert_v2_with_policy(cert_json, expected_src, trusted_hmac_keys, false)
}

/// Same as [`verify_cert_v2`], with an explicit dev-only `allow_unproved` flag.
pub fn verify_cert_v2_with_policy(
    cert_json: &str,
    expected_src: Option<&str>,
    trusted_hmac_keys: &BTreeMap<String, Vec<u8>>,
    allow_unproved: bool,
) -> CertVerifyResult {
    let doc = match parse_json(cert_json) {
        Ok(d) => d,
        Err(e) => return CertVerifyResult::invalid("", format!("invalid certificate JSON: {}", e)),
    };
    if let Err(e) = ensure_no_duplicate_keys(&doc) {
        return CertVerifyResult::invalid("", e);
    }

    let format_id = match doc.get("format_id").and_then(|v| v.as_str()) {
        Some(f) if f == CERT_V2_FORMAT => f.to_string(),
        Some(other) => {
            return CertVerifyResult::invalid(
                other,
                format!(
                    "unsupported format_id '{}' (expected '{}')",
                    other, CERT_V2_FORMAT
                ),
            );
        }
        None => {
            return CertVerifyResult::invalid("", "missing format_id (expected 'ALEPH-CERT-2')");
        }
    };

    let compiler_version = match doc.get("compiler_version").and_then(|v| v.as_str()) {
        Some(v) => v,
        None => return CertVerifyResult::invalid(format_id, "missing compiler_version"),
    };
    if compiler_version != COMPILER_VERSION {
        return CertVerifyResult::invalid(
            format_id,
            format!(
                "compiler_version mismatch: cert='{}', verifier='{}'",
                compiler_version, COMPILER_VERSION
            ),
        );
    }

    let opts_obj = match doc.get("compiler_options") {
        Some(Json::Obj(entries)) => entries,
        _ => return CertVerifyResult::invalid(format_id, "missing or invalid compiler_options object"),
    };
    let mut compiler_options = BTreeMap::new();
    for (k, v) in opts_obj {
        let Some(vs) = v.as_str() else {
            return CertVerifyResult::invalid(
                format_id,
                format!("compiler_options['{}'] must be a string", k),
            );
        };
        compiler_options.insert(k.clone(), vs.to_string());
    }
    for req_key in ["allow_unproved", "opt_level", "require_pure", "target"] {
        if !compiler_options.contains_key(req_key) {
            return CertVerifyResult::invalid(
                format_id,
                format!("compiler_options missing required key '{}'", req_key),
            );
        }
    }

    let rec_source_sha = match doc.get("source_sha256").and_then(|v| v.as_str()) {
        Some(s) => s,
        None => return CertVerifyResult::invalid(format_id, "missing source_sha256"),
    };
    let embedded_src = match doc.get("source").and_then(|v| v.as_str()) {
        Some(s) => s,
        None => {
            return CertVerifyResult::invalid(
                format_id,
                "missing embedded 'source' required for independent recomputation",
            );
        }
    };
    if let Some(exp) = expected_src {
        if exp != embedded_src {
            return CertVerifyResult::invalid(
                format_id,
                "expected source bytes do not match certificate source",
            );
        }
        let exp_sha = sha256_hex(exp.as_bytes());
        if exp_sha != rec_source_sha {
            return CertVerifyResult::invalid(
                format_id,
                format!(
                    "expected source SHA-256 mismatch: cert={}, actual={}",
                    rec_source_sha, exp_sha
                ),
            );
        }
    }

    let rec_ir1 = match doc.get("ir1").and_then(|v| v.as_str()) {
        Some(s) => s,
        None => return CertVerifyResult::invalid(format_id, "missing ir1 field"),
    };
    let rec_alc1 = match doc.get("alc1").and_then(|v| v.as_str()) {
        Some(s) => s,
        None => return CertVerifyResult::invalid(format_id, "missing alc1 field"),
    };
    let rec_effects = match doc.get("effects") {
        Some(j @ Json::Obj(_)) => j.stringify(),
        _ => return CertVerifyResult::invalid(format_id, "missing or invalid effects object"),
    };
    let rec_obligations = match doc.get("obligations").and_then(|v| v.as_arr()) {
        Some(arr) => arr,
        None => return CertVerifyResult::invalid(format_id, "missing obligations array"),
    };
    let counts = match doc.get("counts") {
        Some(j @ Json::Obj(_)) => j,
        _ => return CertVerifyResult::invalid(format_id, "missing counts object"),
    };
    let (Some(rec_proved), Some(rec_refuted), Some(rec_unproved), Some(rec_diags)) = (
        counts.get("proved").and_then(as_exact_usize),
        counts.get("refuted").and_then(as_exact_usize),
        counts.get("unproved").and_then(as_exact_usize),
        counts.get("diagnostics").and_then(as_exact_usize),
    ) else {
        return CertVerifyResult::invalid(
            format_id,
            "counts must contain exact non-negative integers for proved, refuted, unproved, diagnostics",
        );
    };
    let rec_bundle_sha = match doc.get("bundle_sha256").and_then(|v| v.as_str()) {
        Some(s) => s,
        None => return CertVerifyResult::invalid(format_id, "missing bundle_sha256"),
    };

    // Independent recomputation directly from source.
    let computed = match compute_bundle(embedded_src, compiler_version, &compiler_options) {
        Ok(b) => b,
        Err(e) => {
            return CertVerifyResult::invalid(
                format_id,
                format!("independent recomputation failed: {}", e),
            );
        }
    };

    let mut errors = Vec::new();
    if rec_source_sha != computed.source_sha256 {
        errors.push(format!(
            "source_sha256 mismatch: cert={}, recomputed={}",
            rec_source_sha, computed.source_sha256
        ));
    }
    if rec_ir1 != computed.ir1_compact {
        errors.push("ir1 mismatch against independently lowered IR1".into());
    }
    if rec_alc1 != computed.alc1_packed {
        errors.push("alc1 mismatch against independently packed @ALC1".into());
    }
    if rec_effects != computed.effects_canonical {
        errors.push("effects mismatch against independently inferred effects".into());
    }
    if rec_obligations.len() != computed.obligations.len() {
        errors.push(format!(
            "obligation count mismatch: cert={}, recomputed={}",
            rec_obligations.len(),
            computed.obligations.len()
        ));
    } else {
        for (idx, (ob_j, exp_ob)) in rec_obligations
            .iter()
            .zip(computed.obligations.iter())
            .enumerate()
        {
            let id_ok = ob_j.get("id").and_then(as_exact_usize) == Some(idx);
            let label = ob_j.get("label").and_then(|v| v.as_str());
            let kind = ob_j.get("kind").and_then(|v| v.as_str());
            let method = ob_j.get("method").and_then(|v| v.as_str());
            let status = ob_j.get("status").and_then(|v| v.as_str());
            let span = ob_j.get("span").and_then(|v| v.as_str());
            let detail = ob_j.get("detail").and_then(|v| v.as_str());
            let entry_sha = ob_j.get("entry_sha256").and_then(|v| v.as_str());
            if !id_ok
                || label != Some(exp_ob.label.as_str())
                || kind != Some(exp_ob.kind.as_str())
                || method != Some(exp_ob.method.as_str())
                || status != Some(exp_ob.status.as_str())
                || span != Some(exp_ob.span.as_str())
                || detail != Some(exp_ob.detail.as_str())
                || entry_sha != Some(exp_ob.entry_sha256.as_str())
            {
                errors.push(format!(
                    "obligation #{} mismatch against independent recomputation",
                    idx
                ));
                break;
            }
        }
    }
    if rec_proved != computed.proved
        || rec_refuted != computed.refuted
        || rec_unproved != computed.unproved
        || rec_diags != computed.diagnostics
    {
        errors.push(format!(
            "counts mismatch: cert=({},{},{},{}), recomputed=({},{},{},{})",
            rec_proved,
            rec_refuted,
            rec_unproved,
            rec_diags,
            computed.proved,
            computed.refuted,
            computed.unproved,
            computed.diagnostics
        ));
    }
    if rec_bundle_sha != computed.bundle_sha256 {
        errors.push(format!(
            "bundle_sha256 mismatch: cert={}, recomputed={}",
            rec_bundle_sha, computed.bundle_sha256
        ));
    }

    let integrity_ok = errors.is_empty();
    let mut identity_trusted = false;
    let mut key_id_out = None;
    let mut sig_valid_or_absent = true;
    let mut status = if integrity_ok {
        CertTrustStatus::IntegrityOnlyUnsigned
    } else {
        CertTrustStatus::Invalid
    };

    // Inspect optional authenticity signature.
    if let Some(sig_val) = doc.get("signature") {
        if !matches!(sig_val, Json::Null) {
            let sig_obj_ok = matches!(sig_val, Json::Obj(_));
            if !sig_obj_ok {
                errors.push("signature field must be an object".into());
                sig_valid_or_absent = false;
                status = CertTrustStatus::Invalid;
            } else {
                let alg = sig_val.get("alg").and_then(|v| v.as_str()).unwrap_or("");
                let kid = sig_val.get("key_id").and_then(|v| v.as_str()).unwrap_or("");
                let sig_hex = sig_val.get("sig_hex").and_then(|v| v.as_str()).unwrap_or("");
                if alg != SIG_ALG_HMAC_SHA256 {
                    errors.push(format!(
                        "unsupported signature alg '{}' (expected '{}')",
                        alg, SIG_ALG_HMAC_SHA256
                    ));
                    sig_valid_or_absent = false;
                    status = CertTrustStatus::Invalid;
                } else if kid.trim().is_empty() {
                    errors.push("signature missing non-empty key_id".into());
                    sig_valid_or_absent = false;
                    status = CertTrustStatus::Invalid;
                } else {
                    key_id_out = Some(kid.to_string());
                    let decoded = hex_to_bytes(sig_hex);
                    match decoded {
                        Some(sig_bytes) if sig_bytes.len() == 32 => {
                            if let Some(pinned_key) = trusted_hmac_keys.get(kid) {
                                let expected_mac = sign_frame_hmac(pinned_key, &computed.frame_bytes);
                                if ct_eq(&sig_bytes, &expected_mac) {
                                    identity_trusted = integrity_ok;
                                    if integrity_ok {
                                        status = CertTrustStatus::TrustedSignatureValid;
                                    }
                                } else {
                                    errors.push(format!(
                                        "HMAC-SHA256 signature mismatch for pinned key_id '{}'",
                                        kid
                                    ));
                                    sig_valid_or_absent = false;
                                    status = CertTrustStatus::Invalid;
                                }
                            } else if integrity_ok {
                                status = CertTrustStatus::IntegrityValidIdentityUntrusted;
                            }
                        }
                        _ => {
                            errors.push("signature sig_hex must be 64 valid hex characters".into());
                            sig_valid_or_absent = false;
                            status = CertTrustStatus::Invalid;
                        }
                    }
                }
            }
        }
    }

    // Fail-closed bundle policy on refuted, unproved (unless dev override), or diagnostics.
    let policy_ok = computed.refuted == 0
        && (allow_unproved || computed.unproved == 0)
        && computed.diagnostics == 0;
    if !policy_ok {
        errors.push(format!(
            "bundle policy rejected: refuted={} unproved={} diagnostics={}",
            computed.refuted, computed.unproved, computed.diagnostics
        ));
        status = CertTrustStatus::Invalid;
    }

    let valid = integrity_ok && sig_valid_or_absent && policy_ok;
    CertVerifyResult {
        valid,
        integrity_ok,
        identity_trusted: identity_trusted && valid,
        status: if valid { status } else { CertTrustStatus::Invalid },
        format_id,
        bundle_sha256: computed.bundle_sha256,
        key_id: key_id_out,
        proved: computed.proved,
        refuted: computed.refuted,
        unproved: computed.unproved,
        diagnostics: computed.diagnostics,
        errors,
    }
}
