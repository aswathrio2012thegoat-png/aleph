//! ALEPH v0.9 P0 — `@ALEPH-CERT-2` Trust & Proof Certificate Layer.
//!
//! Pure-Rust, zero external dependencies. Preserves `@ALEPH-CERT-1` in `prover_ext.rs`
//! for backward compatibility while addressing its delimiter ambiguity and trust-claim gaps:
//! - Canonical length-prefixed framing (`"{len}:{bytes}\n"`) over every bound field:
//!   `format_id`, `compiler_version`, `compiler_options`, `source_sha256`, `source`,
//!   `ir1`, `alc1`, `effects`, every obligation record, and summary counts.
//! - Independent verifier recomputes `ir1`, `alc1`, `effects`, obligations, and counts
//!   from `source` and fails closed on any mismatch or unverified status when claimed verified.
//! - Explicit separation between **integrity** (SHA-256 hash) and **authenticity** (optional
//!   HMAC-SHA256 signature checked ONLY against a caller-supplied pinned key-ring allow-list).
//!   Unsigned certs or unknown `key_id`s MUST report `IDENTITY_UNTRUSTED` — never "trusted".

use crate::effects;
use crate::ir;
use crate::json::{parse_json, Json};
use crate::math::applied::{hmac_sha256, sha256_hex};
use crate::parser::parse;
use crate::printer::pack_ai;
use crate::prover::ProofStatus;
use crate::prover_ext::verify_program_parallel;
use std::collections::BTreeMap;

pub const CERT2_FORMAT: &str = "ALEPH-CERT-2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cert2Options {
    pub opt_level: String,
    pub target: String,
    pub require_pure: Vec<String>,
    pub allow_unproved: bool,
}

impl Default for Cert2Options {
    fn default() -> Self {
        Self {
            opt_level: "z".into(),
            target: "vm".into(),
            require_pure: Vec::new(),
            allow_unproved: false,
        }
    }
}

impl Cert2Options {
    pub fn canonical(&self) -> String {
        let mut rp = self.require_pure.clone();
        rp.sort();
        rp.dedup();
        format!(
            "allow_unproved={};opt_level={};require_pure={};target={}",
            self.allow_unproved,
            self.opt_level,
            rp.join(","),
            self.target
        )
    }
}

/// Optional signer credentials (never logged or serialized into cert).
#[derive(Clone)]
pub struct HmacKey {
    pub key_id: String,
    pub secret: Vec<u8>,
}

fn push_lp(buf: &mut String, field: &str) {
    buf.push_str(&format!("{}:{}\n", field.len(), field));
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn status_str(st: ProofStatus) -> &'static str {
    match st {
        ProofStatus::Proved => "PROVED",
        ProofStatus::Refuted => "REFUTED",
        ProofStatus::Unproved => "UNPROVED",
    }
}

fn canonical_payload(
    compiler_version: &str,
    options_canon: &str,
    source_sha256: &str,
    source: &str,
    ir1: &str,
    alc1: &str,
    effects_canon: &str,
    obligations: &[(String, String, String, String, String)], // (label, method, status, span, detail)
    counts: (usize, usize, usize, usize),
) -> String {
    let mut buf = String::new();
    push_lp(&mut buf, CERT2_FORMAT);
    push_lp(&mut buf, compiler_version);
    push_lp(&mut buf, options_canon);
    push_lp(&mut buf, source_sha256);
    push_lp(&mut buf, source);
    push_lp(&mut buf, ir1);
    push_lp(&mut buf, alc1);
    push_lp(&mut buf, effects_canon);
    push_lp(&mut buf, &obligations.len().to_string());
    for (label, method, status, span, detail) in obligations {
        push_lp(&mut buf, label);
        push_lp(&mut buf, method);
        push_lp(&mut buf, status);
        push_lp(&mut buf, span);
        push_lp(&mut buf, detail);
    }
    push_lp(&mut buf, &format!("{},{},{},{}", counts.0, counts.1, counts.2, counts.3));
    buf
}

fn compute_cert_fields(source: &str, opts: &Cert2Options) -> Result<(String, String, String, Vec<(String, String, String, String, String)>, (usize, usize, usize, usize), bool), String> {
    let prog = parse(source).map_err(|d| d.to_string())?;
    let report = verify_program_parallel(&prog);
    let ir_rep = ir::optimize_and_validate(&ir::lower_program(&prog));
    let ir1 = ir::emit_compact(&ir_rep.optimized);
    let alc1 = pack_ai(&prog);
    let eff_canon = effects::effects_to_json(&prog).stringify();
    let pure_viols = effects::check_require_pure(&prog, &opts.require_pure);
    let mut obligations = Vec::with_capacity(report.proofs.len());
    for p in &report.proofs {
        obligations.push((
            p.label.clone(),
            p.method.to_string(),
            status_str(p.status).to_string(),
            p.span.to_string(),
            p.detail.clone(),
        ));
    }
    let diag_count = report.diagnostics.len() + pure_viols.len();
    let counts = (report.proved_count(), report.refuted_count(), report.unproved_count(), diag_count);
    let verified = counts.1 == 0 && counts.3 == 0 && (opts.allow_unproved || counts.2 == 0);
    Ok((ir1, alc1, eff_canon, obligations, counts, verified))
}

/// Emit a canonical length-prefixed `@ALEPH-CERT-2` proof certificate JSON.
/// If `signer` is `None`, the certificate carries integrity (`payload_sha256`) only
/// and explicitly marks `identity_status: "IDENTITY_UNTRUSTED"`.
pub fn emit_cert2(source: &str, opts: &Cert2Options, signer: Option<&HmacKey>) -> Result<Json, String> {
    let compiler_version = format!("aleph-{}", env!("CARGO_PKG_VERSION"));
    let opts_canon = opts.canonical();
    let src_sha = sha256_hex(source.as_bytes());
    let (ir1, alc1, eff_canon, obligations, counts, verified) = compute_cert_fields(source, opts)?;
    let payload = canonical_payload(
        &compiler_version,
        &opts_canon,
        &src_sha,
        source,
        &ir1,
        &alc1,
        &eff_canon,
        &obligations,
        counts,
    );
    let payload_sha = sha256_hex(payload.as_bytes());

    let (sig_json, identity_status) = match signer {
        Some(k) => {
            if k.key_id.trim().is_empty() || k.secret.is_empty() {
                return Err("CERT-2 signer key_id and secret must be non-empty".into());
            }
            let mac = hmac_sha256(&k.secret, payload.as_bytes());
            (
                Json::obj(vec![
                    ("alg", Json::s("hmac-sha256")),
                    ("key_id", Json::s(&k.key_id)),
                    ("sig_hex", Json::s(hex_lower(&mac))),
                ]),
                "SIGNED_BY_KEY_ID",
            )
        }
        None => (Json::Null, "IDENTITY_UNTRUSTED"),
    };

    let obs_json: Vec<Json> = obligations
        .iter()
        .map(|(label, method, status, span, detail)| {
            Json::obj(vec![
                ("label", Json::s(label)),
                ("method", Json::s(method)),
                ("status", Json::s(status)),
                ("span", Json::s(span)),
                ("detail", Json::s(detail)),
            ])
        })
        .collect();

    Ok(Json::obj(vec![
        ("format", Json::s(CERT2_FORMAT)),
        ("compiler_version", Json::s(compiler_version)),
        ("options", Json::s(opts_canon)),
        ("source_sha256", Json::s(src_sha)),
        ("source", Json::s(source)),
        ("ir1", Json::s(ir1)),
        ("alc1", Json::s(alc1)),
        ("effects", Json::s(eff_canon)),
        ("obligations", Json::Arr(obs_json)),
        ("proved", Json::Num(counts.0 as f64)),
        ("refuted", Json::Num(counts.1 as f64)),
        ("unproved", Json::Num(counts.2 as f64)),
        ("diagnostics", Json::Num(counts.3 as f64)),
        ("verified", Json::Bool(verified)),
        ("payload_sha256", Json::s(payload_sha)),
        ("signature", sig_json),
        ("identity_status", Json::s(identity_status)),
    ]))
}

fn parse_opts_canon(s: &str) -> Result<Cert2Options, String> {
    let mut opts = Cert2Options::default();
    for part in s.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            return Err(format!("CERT-2 malformed options clause '{}'", part));
        };
        match k {
            "allow_unproved" => {
                opts.allow_unproved = match v {
                    "true" => true,
                    "false" => false,
                    _ => return Err("CERT-2 invalid allow_unproved option".into()),
                };
            }
            "opt_level" => opts.opt_level = v.to_string(),
            "target" => opts.target = v.to_string(),
            "require_pure" => {
                opts.require_pure = if v.is_empty() {
                    Vec::new()
                } else {
                    v.split(',').map(str::to_string).collect()
                };
            }
            other => return Err(format!("CERT-2 unknown option '{}'", other)),
        }
    }
    Ok(opts)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cert2VerifyResult {
    pub integrity_ok: bool,
    pub identity_status: String, // "IDENTITY_TRUSTED:<key_id>" | "IDENTITY_UNTRUSTED"
    pub verified: bool,
    pub payload_sha256: String,
    pub summary: String,
}

/// Independently verify an `@ALEPH-CERT-2` certificate JSON against optional external `source`
/// and optional pinned HMAC key ring (`key_id -> secret`). Fails closed on any mismatch.
pub fn verify_cert2(
    cert_json: &str,
    external_source: Option<&str>,
    trusted_keys: &BTreeMap<String, Vec<u8>>,
) -> Result<Cert2VerifyResult, String> {
    let doc = parse_json(cert_json).map_err(|e| format!("CERT-2 parse error: {}", e))?;
    let fmt = doc.get("format").and_then(|v| v.as_str()).unwrap_or("");
    if fmt != CERT2_FORMAT {
        return Err(format!("CERT-2 rejected: expected format '{}', got '{}'", CERT2_FORMAT, fmt));
    }
    let comp_ver = doc.get("compiler_version").and_then(|v| v.as_str()).ok_or("CERT-2 missing compiler_version")?;
    let opts_raw = doc.get("options").and_then(|v| v.as_str()).ok_or("CERT-2 missing options")?;
    let opts = parse_opts_canon(opts_raw)?;
    if opts.canonical() != opts_raw {
        return Err("CERT-2 rejected: non-canonical options string".into());
    }
    let claimed_src_sha = doc.get("source_sha256").and_then(|v| v.as_str()).ok_or("CERT-2 missing source_sha256")?;
    let embedded_src = doc.get("source").and_then(|v| v.as_str()).ok_or("CERT-2 missing source")?;
    if let Some(ext) = external_source {
        if ext != embedded_src {
            return Err("CERT-2 rejected: external source does not match embedded source".into());
        }
    }
    let actual_src_sha = sha256_hex(embedded_src.as_bytes());
    if actual_src_sha != claimed_src_sha {
        return Err("CERT-2 rejected: source_sha256 mismatch".into());
    }
    let claimed_ir1 = doc.get("ir1").and_then(|v| v.as_str()).ok_or("CERT-2 missing ir1")?;
    let claimed_alc1 = doc.get("alc1").and_then(|v| v.as_str()).ok_or("CERT-2 missing alc1")?;
    let claimed_eff = doc.get("effects").and_then(|v| v.as_str()).ok_or("CERT-2 missing effects")?;
    let claimed_obs = doc.get("obligations").and_then(|v| v.as_arr()).ok_or("CERT-2 missing obligations")?;
    let claimed_counts = (
        doc.get("proved").and_then(|v| v.as_f64()).ok_or("CERT-2 missing proved")? as usize,
        doc.get("refuted").and_then(|v| v.as_f64()).ok_or("CERT-2 missing refuted")? as usize,
        doc.get("unproved").and_then(|v| v.as_f64()).ok_or("CERT-2 missing unproved")? as usize,
        doc.get("diagnostics").and_then(|v| v.as_f64()).ok_or("CERT-2 missing diagnostics")? as usize,
    );
    let claimed_verified = doc.get("verified").and_then(|v| v.as_bool()).ok_or("CERT-2 missing verified")?;
    let claimed_payload_sha = doc.get("payload_sha256").and_then(|v| v.as_str()).ok_or("CERT-2 missing payload_sha256")?;

    // Check compiler version matches local verifier (fail-closed against version drift)
    let local_ver = format!("aleph-{}", env!("CARGO_PKG_VERSION"));
    if comp_ver != local_ver {
        return Err(format!("CERT-2 rejected: compiler_version '{}' != local '{}'", comp_ver, local_ver));
    }

    // Recompute everything independently from source
    let (ir1, alc1, eff_canon, obs, counts, verified) = compute_cert_fields(embedded_src, &opts)?;
    if claimed_ir1 != ir1 { return Err("CERT-2 rejected: ir1 mismatch after recomputation".into()); }
    if claimed_alc1 != alc1 { return Err("CERT-2 rejected: alc1 mismatch after recomputation".into()); }
    if claimed_eff != eff_canon { return Err("CERT-2 rejected: effects mismatch after recomputation".into()); }
    if claimed_counts != counts { return Err("CERT-2 rejected: summary counts mismatch".into()); }
    if claimed_verified != verified { return Err("CERT-2 rejected: verified flag mismatch".into()); }
    if !verified {
        return Err(format!(
            "CERT-2 rejected: unverified program (proved={}, refuted={}, unproved={}, diagnostics={})",
            counts.0, counts.1, counts.2, counts.3
        ));
    }
    if claimed_obs.len() != obs.len() {
        return Err("CERT-2 rejected: obligation count mismatch".into());
    }
    for (i, (cj, expect)) in claimed_obs.iter().zip(obs.iter()).enumerate() {
        let got = (
            cj.get("label").and_then(|v| v.as_str()).unwrap_or(""),
            cj.get("method").and_then(|v| v.as_str()).unwrap_or(""),
            cj.get("status").and_then(|v| v.as_str()).unwrap_or(""),
            cj.get("span").and_then(|v| v.as_str()).unwrap_or(""),
            cj.get("detail").and_then(|v| v.as_str()).unwrap_or(""),
        );
        let exp = (expect.0.as_str(), expect.1.as_str(), expect.2.as_str(), expect.3.as_str(), expect.4.as_str());
        if got != exp {
            return Err(format!("CERT-2 rejected: obligation[{}] mismatch", i));
        }
    }

    // Verify canonical length-prefixed payload digest
    let payload = canonical_payload(comp_ver, opts_raw, &actual_src_sha, embedded_src, &ir1, &alc1, &eff_canon, &obs, counts);
    let actual_payload_sha = sha256_hex(payload.as_bytes());
    if actual_payload_sha != claimed_payload_sha {
        return Err("CERT-2 rejected: payload_sha256 mismatch".into());
    }

    // Distinguish integrity from authenticity: never claim trusted identity unless key_id is in trusted_keys!
    let identity_status = match doc.get("signature") {
        None | Some(Json::Null) => "IDENTITY_UNTRUSTED".to_string(),
        Some(sig_obj) => {
            let alg = sig_obj.get("alg").and_then(|v| v.as_str()).unwrap_or("");
            let key_id = sig_obj.get("key_id").and_then(|v| v.as_str()).unwrap_or("");
            let sig_hex = sig_obj.get("sig_hex").and_then(|v| v.as_str()).unwrap_or("");
            if alg != "hmac-sha256" {
                return Err(format!("CERT-2 rejected: unsupported signature alg '{}'", alg));
            }
            if let Some(secret) = trusted_keys.get(key_id) {
                let expected_mac = hex_lower(&hmac_sha256(secret, payload.as_bytes()));
                if !ct_eq(expected_mac.as_bytes(), sig_hex.as_bytes()) {
                    return Err(format!("CERT-2 rejected: invalid HMAC signature for key_id '{}'", key_id));
                }
                format!("IDENTITY_TRUSTED:{}", key_id)
            } else {
                // Unknown key_id cannot establish trusted identity
                "IDENTITY_UNTRUSTED".to_string()
            }
        }
    };

    let summary = format!(
        "CERT2_VALID | INTEGRITY_VALID | {} | proved={} refuted={} unproved={} diagnostics={} | sha256={}",
        identity_status, counts.0, counts.1, counts.2, counts.3, &actual_payload_sha[..16]
    );
    Ok(Cert2VerifyResult {
        integrity_ok: true,
        identity_status,
        verified,
        payload_sha256: actual_payload_sha,
        summary,
    })
}
