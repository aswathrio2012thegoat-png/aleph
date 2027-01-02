# ALEPH Phase 6 — Gradual Self-Hosting Roadmap

> **Policy:** Keep the zero-crate Rust host compiler (`src/`) intact and production-verified until Stage 5 fixed-point bootstrap reproduces bit-for-bit identical digests. No destructive rewrites.

| Stage | Goal | Deliverable | Exit Gate | Status |
|---|---|---|---|---|
| **Stage 0** | Compiler utility seed in `.al` | `selfhost/stage0_lexer_subset.al` (ASCII token classifier + rolling mixer + proven `digit_bounds` lemma) | Passes `aleph check` and `aleph run` on host VM | **Delivered** |
| **Stage 1a** | ASCII tokenizer state-machine kernel in `.al` | `selfhost/stage1_tokenizer.al` (digits, identifiers, keyword sigs, escaped strings, `//` comments, two-char ops, whitespace, newlines + 5 proven bound theorems) | Passes `aleph check` (0 refuted, 0 unproved) and `aleph run` on host VM | **Delivered** |
| **Stage 1b** | Full lexer & canonical printer in `.al` | `selfhost/lexer.al`, `selfhost/printer.al` | Differential token/AST equality vs `src/lexer.rs` + `src/printer.rs` on `examples/*.al` | Planned |
| **Stage 2** | Recursive-descent parser & `@IR1` emitter in `.al` | `selfhost/parser.al`, `selfhost/ir_emit.al` | `parse_compact(emit_compact(ir_al)) == parse_compact(emit_compact(ir_rs))` | Planned |
| **Stage 3** | Type, SI-unit, and `AES` capability checker in `.al` | `selfhost/types.al`, `selfhost/effects.al` | Differential diagnostic parity vs Rust host on positive + adversarial corpus | Planned |
| **Stage 4** | Prover kernel & `ASME` ownership checker in `.al` | `selfhost/prover.al`, `selfhost/asme.al` | Verified with `AVF` property tests & `S001..S009` parity suite | Planned |
| **Stage 5** | Reproducible fixed-point bootstrap | Pinned seed release compiles ALEPH compiler → `gen1`, `gen1` compiles → `gen2` | `sha256(gen1) == sha256(gen2)` across Linux/macOS/Windows | Planned |
