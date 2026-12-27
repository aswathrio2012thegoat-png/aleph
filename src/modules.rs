//! ALEPH v0.8.0 Sandboxed Local Module Resolver (`import "path.al"`).
//!
//! Resolves relative `.al` module imports confined strictly to the entry
//! project root (rejects absolute paths, `..` traversal, and symlink escapes),
//! detects circular dependencies, deduplicates repeated imports, and computes
//! SHA-256 content digests for every imported file.

use crate::ast::{ImportDecl, Item, Program};
use crate::math::applied::sha256_hex;
use crate::parser::parse;
use crate::span::{Diagnostic, Span};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ModuleInfo {
    pub logical_path: String,
    pub canonical_path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct ResolvedProgram {
    pub program: Program,
    pub modules: Vec<ModuleInfo>,
}

/// Resolve all local `import` declarations in `entry_path` relative to its parent directory.
pub fn resolve_file(entry_path: &Path) -> Result<ResolvedProgram, Diagnostic> {
    let src = fs::read_to_string(entry_path).map_err(|e| {
        Diagnostic::error(
            "E300",
            Span::new(1, 1, 0, 0),
            format!("cannot read module '{}': {}", entry_path.display(), e),
        )
    })?;
    let root = entry_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let canon_entry = fs::canonicalize(entry_path).unwrap_or_else(|_| entry_path.to_path_buf());
    resolve_internal(&src, Some(&canon_entry), &canon_root)
}

/// Resolve imports embedded in `src` relative to `root` directory (for tests/MCP).
pub fn resolve_source_with_root(src: &str, root: &Path) -> Result<ResolvedProgram, Diagnostic> {
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    resolve_internal(src, None, &canon_root)
}

fn resolve_internal(
    entry_src: &str,
    canon_entry: Option<&Path>,
    canon_root: &Path,
) -> Result<ResolvedProgram, Diagnostic> {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<PathBuf> = Vec::new();
    let mut modules: Vec<ModuleInfo> = Vec::new();
    let mut items: Vec<Item> = Vec::new();

    if let Some(p) = canon_entry {
        stack.push(p.to_path_buf());
        visited.insert(p.to_path_buf());
    }

    let entry_prog = parse(entry_src)?;
    for item in entry_prog.items {
        if let Item::Import(imp) = item {
            load_import(
                &imp,
                canon_entry.and_then(|p| p.parent()).unwrap_or(canon_root),
                canon_root,
                &mut visited,
                &mut stack,
                &mut modules,
                &mut items,
            )?;
        } else {
            items.push(item);
        }
    }

    if canon_entry.is_some() {
        stack.pop();
    }

    Ok(ResolvedProgram {
        program: Program { items },
        modules,
    })
}

fn safe_resolve_path(
    imp: &ImportDecl,
    current_dir: &Path,
    canon_root: &Path,
) -> Result<PathBuf, Diagnostic> {
    let raw = imp.path.trim();
    if raw.is_empty() {
        return Err(Diagnostic::error("E302", imp.span, "empty import path"));
    }
    let rel = Path::new(raw);
    if rel.is_absolute() {
        return Err(Diagnostic::error(
            "E302",
            imp.span,
            format!("absolute import paths are disallowed: '{}'", raw),
        ));
    }
    for comp in rel.components() {
        match comp {
            Component::RootDir | Component::Prefix(_) => {
                return Err(Diagnostic::error(
                    "E302",
                    imp.span,
                    format!("import path must be relative to project root: '{}'", raw),
                ));
            }
            Component::ParentDir => {
                // Check logical parent escape against canon_root before touching FS
                let test = current_dir.join(rel);
                let mut normalized = PathBuf::new();
                for c in test.components() {
                    match c {
                        Component::ParentDir => { normalized.pop(); }
                        Component::CurDir => {}
                        other => normalized.push(other.as_os_str()),
                    }
                }
                if !normalized.starts_with(canon_root) {
                    return Err(Diagnostic::error(
                        "E302",
                        imp.span,
                        format!(
                            "import '{}' escapes project root '{}' (blocked)",
                            raw,
                            canon_root.display()
                        ),
                    ));
                }
            }
            _ => {}
        }
    }

    let mut candidate = current_dir.join(rel);
    if !candidate.exists() && candidate.extension().is_none() {
        candidate.set_extension("al");
    }
    if !candidate.exists() {
        // Also allow root-relative import
        let mut alt = canon_root.join(rel);
        if !alt.exists() && alt.extension().is_none() {
            alt.set_extension("al");
        }
        if alt.exists() {
            candidate = alt;
        }
    }

    let canon = fs::canonicalize(&candidate).map_err(|e| {
        Diagnostic::error(
            "E303",
            imp.span,
            format!("cannot resolve import '{}': {}", raw, e),
        )
    })?;

    if !canon.starts_with(canon_root) {
        return Err(Diagnostic::error(
            "E302",
            imp.span,
            format!(
                "import '{}' escapes project root '{}' (blocked)",
                raw,
                canon_root.display()
            ),
        ));
    }
    Ok(canon)
}

fn load_import(
    imp: &ImportDecl,
    current_dir: &Path,
    canon_root: &Path,
    visited: &mut HashSet<PathBuf>,
    stack: &mut Vec<PathBuf>,
    modules: &mut Vec<ModuleInfo>,
    out_items: &mut Vec<Item>,
) -> Result<(), Diagnostic> {
    let canon = safe_resolve_path(imp, current_dir, canon_root)?;
    if stack.contains(&canon) {
        return Err(Diagnostic::error(
            "E301",
            imp.span,
            format!("circular import detected: '{}'", imp.path),
        ));
    }
    if visited.contains(&canon) {
        return Ok(());
    }

    let mod_src = fs::read_to_string(&canon).map_err(|e| {
        Diagnostic::error(
            "E303",
            imp.span,
            format!("cannot read imported module '{}': {}", imp.path, e),
        )
    })?;
    let digest = sha256_hex(mod_src.as_bytes());
    let mod_prog = parse(&mod_src).map_err(|mut d| {
        d.message = format!("in imported module '{}': {}", imp.path, d.message);
        d
    })?;

    visited.insert(canon.clone());
    stack.push(canon.clone());
    let next_dir = canon.parent().unwrap_or(canon_root);

    for item in mod_prog.items {
        if let Item::Import(sub) = item {
            load_import(&sub, next_dir, canon_root, visited, stack, modules, out_items)?;
        } else {
            out_items.push(item);
        }
    }

    stack.pop();
    modules.push(ModuleInfo {
        logical_path: imp.path.clone(),
        canonical_path: canon,
        sha256: digest,
    });
    Ok(())
}
