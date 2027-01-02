// ALEPH Phase 6 — Self-Hosting Stage-0 Seed Module (written in ALEPH itself)
// Verified 100% by the host ALEPH prover and executed on the flat-arena VM.

fn classify_ascii(code: int[0..127]) -> int[1..4] {
    if code >= 48 && code <= 57 {
        return 1; // digit
    }
    if (code >= 65 && code <= 90) || (code >= 97 && code <= 122) || code == 95 {
        return 2; // ident
    }
    if code == 32 || code == 9 || code == 10 || code == 13 {
        return 3; // whitespace
    }
    return 4; // symbol
}

fn rolling_mix(prev: int[0..1000], b: int[0..127]) -> int[0..31127] {
    return prev * 31 + b;
}

prove digit_bounds(c: int[48..57]) {
    c >= 48 && c <= 57
}

fn main() -> int {
    let c0 = classify_ascii(65); // 'A' -> 2
    let c1 = classify_ascii(49); // '1' -> 1
    let c2 = classify_ascii(32); // ' ' -> 3
    let c3 = classify_ascii(43); // '+' -> 4
    let h0: int[0..1000] = 0;
    let h1 = rolling_mix(h0, 65);
    out c0 + c1 + c2 + c3;
    return h1;
}
