//! Regression test for task #eff793 (`feat/v0.9.1-p0-cycle1`):
//! Proves the `repl_lsp <-> mcp` dependency cycle is broken (`repl_lsp.rs` no longer
//! imports `crate::mcp` or references `mcp::`), while preserving REPL/LSP behavior.

use crate::repl_lsp::{eval_repl_lines, lsp_hover_markdown};
use std::fs;

#[test]
fn p0_cycle1_repl_lsp_does_not_depend_on_mcp() {
    let txt = fs::read_to_string("src/repl_lsp.rs").unwrap();
    let code: String = txt
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!code.contains("crate::mcp"), "cycle regression: repl_lsp.rs imports crate::mcp");
    assert!(!code.contains("mcp::"), "cycle regression: repl_lsp.rs references mcp::");

    // Verify REPL & LSP behavior remains intact (using CARGO_PKG_VERSION)
    let out = eval_repl_lines(&["let x = 2 + 3", "x * 4"]);
    assert_eq!(out, vec!["20"], "out={:?}", out);

    let hover = lsp_hover_markdown("fn dbl(n: int) -> int { return n * 2 }\n", 0, 4).unwrap();
    assert!(hover.contains("fn dbl"), "hover={}", hover);
}
