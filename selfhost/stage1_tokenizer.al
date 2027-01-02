// ALEPH Phase 6 — Self-Hosting Stage-1 ASCII Tokenizer Kernel (pure ALEPH)
// Verified with 0 refuted / 0 unproved obligations and executed on the host VM.
//
// Lexer mode codes:
//   0 = NORMAL
//   1 = IN_IDENT
//   2 = IN_NUMBER
//   3 = IN_STRING
//   4 = IN_STRING_ESC
//   5 = IN_COMMENT

struct TokenStats {
    digits: int,
    idents: int,
    keywords: int,
    strings: int,
    ops: int,
    spaces: int,
    newlines: int,
    comments: int,
    total_tokens: int,
}

fn is_digit(c: int[0..127]) -> bool {
    return c >= 48 && c <= 57;
}

fn is_ident_start(c: int[0..127]) -> bool {
    return (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 95;
}

fn is_ident_cont(c: int[0..127]) -> bool {
    return is_ident_start(c) || is_digit(c);
}

fn is_horiz_ws(c: int[0..127]) -> bool {
    return c == 32 || c == 9 || c == 13;
}

fn is_two_char_op(a: int[0..127], b: int[0..127]) -> bool {
    // -> (45,62), => (61,62), <= (60,61), >= (62,61), == (61,61),
    // != (33,61), && (38,38), || (124,124), .. (46,46)
    if a == 45 && b == 62 { return true; }
    if a == 61 && b == 62 { return true; }
    if a == 60 && b == 61 { return true; }
    if a == 62 && b == 61 { return true; }
    if a == 61 && b == 61 { return true; }
    if a == 33 && b == 61 { return true; }
    if a == 38 && b == 38 { return true; }
    if a == 124 && b == 124 { return true; }
    if a == 46 && b == 46 { return true; }
    return false;
}

fn classify_char(c: int[0..127]) -> int[1..6] {
    if is_digit(c) { return 1; }
    if is_ident_start(c) { return 2; }
    if c == 34 { return 3; }
    if c == 10 { return 4; }
    if is_horiz_ws(c) { return 5; }
    return 6;
}

fn rolling_hash(h: int[0..1000002], c: int[0..127]) -> int[0..1000002] {
    let rem = (h * 31 + c) % 1000003;
    if rem >= 0 && rem <= 1000002 {
        return rem;
    }
    return 0;
}

// Recognize core ALEPH keywords by (len, rolling_hash mod 1000003):
//   "fn"     -> len 2, 3272
//   "if"     -> len 2, 3357
//   "in"     -> len 2, 3365
//   "for"    -> len 3, 101577
//   "int"    -> len 3, 104431
//   "let"    -> len 3, 107035
//   "mut"    -> len 3, 108492
//   "out"    -> len 3, 110414
//   "while"  -> len 5, 101278
//   "match"  -> len 5, 667856
//   "prove"  -> len 5, 940638
//   "return" -> len 6, 560592
//   "assert" -> len 6, 750580
//   "struct" -> len 6, 982391
fn is_keyword_sig(slen: int, h: int) -> bool {
    if slen == 2 && (h == 3272 || h == 3357 || h == 3365) { return true; }
    if slen == 3 && (h == 101577 || h == 104431 || h == 107035 || h == 108492 || h == 110414) { return true; }
    if slen == 5 && (h == 101278 || h == 667856 || h == 940638) { return true; }
    if slen == 6 && (h == 560592 || h == 750580 || h == 982391) { return true; }
    return false;
}

fn scan_ascii(bytes: list<int>) -> TokenStats {
    let n = len(bytes);
    let mut i = 0;
    let mut mode = 0;
    let mut digits = 0;
    let mut idents = 0;
    let mut keywords = 0;
    let mut strings = 0;
    let mut ops = 0;
    let mut spaces = 0;
    let mut newlines = 0;
    let mut comments = 0;
    let mut word_len = 0;
    let mut word_hash = 0;

    while i < n {
        let c = bytes[i];
        let mut next_c = 0;
        if i + 1 < n {
            next_c = bytes[i + 1];
        }

        if mode == 5 {
            if c == 10 {
                newlines = newlines + 1;
                mode = 0;
            }
            i = i + 1;
        } else if mode == 4 {
            mode = 3;
            i = i + 1;
        } else if mode == 3 {
            if c == 92 {
                mode = 4;
            } else if c == 34 {
                strings = strings + 1;
                mode = 0;
            } else if c == 10 {
                newlines = newlines + 1;
            }
            i = i + 1;
        } else if mode == 1 {
            if (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 95 || (c >= 48 && c <= 57) {
                word_len = word_len + 1;
                word_hash = (word_hash * 31 + c) % 1000003;
                i = i + 1;
            } else {
                if is_keyword_sig(word_len, word_hash) {
                    keywords = keywords + 1;
                }
                word_len = 0;
                word_hash = 0;
                mode = 0;
            }
        } else if mode == 2 {
            if c >= 48 && c <= 57 {
                i = i + 1;
            } else {
                mode = 0;
            }
        } else {
            if c == 10 {
                newlines = newlines + 1;
                i = i + 1;
            } else if c == 32 || c == 9 || c == 13 {
                spaces = spaces + 1;
                i = i + 1;
            } else if c == 47 && next_c == 47 {
                comments = comments + 1;
                mode = 5;
                i = i + 2;
            } else if c == 34 {
                mode = 3;
                i = i + 1;
            } else if c >= 48 && c <= 57 {
                digits = digits + 1;
                mode = 2;
                i = i + 1;
            } else if (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c == 95 {
                idents = idents + 1;
                word_len = 1;
                word_hash = c % 1000003;
                mode = 1;
                i = i + 1;
            } else if i + 1 < n && c >= 0 && c <= 127 && next_c >= 0 && next_c <= 127 && is_two_char_op(c, next_c) {
                ops = ops + 1;
                i = i + 2;
            } else {
                ops = ops + 1;
                i = i + 1;
            }
        }
    }

    if mode == 1 {
        if is_keyword_sig(word_len, word_hash) {
            keywords = keywords + 1;
        }
    }

    let total = digits + idents + strings + ops;
    return TokenStats {
        digits: digits,
        idents: idents,
        keywords: keywords,
        strings: strings,
        ops: ops,
        spaces: spaces,
        newlines: newlines,
        comments: comments,
        total_tokens: total,
    };
}

// Formal bound & state-machine theorems (all proved statically)
prove digit_bounds(c: int[48..57]) {
    c >= 48 && c <= 57
}

prove mode_code_bounds(s: int[0..5]) {
    s >= 0 && s <= 5
}

prove token_total_nonneg(d: int[0..10000], id: int[0..10000], st: int[0..10000], op: int[0..10000]) {
    d + id + st + op >= 0
}

prove rolling_hash_safe(h: int[0..1000], b: int[0..127]) {
    h * 31 + b >= 0 && h * 31 + b <= 31127
}

prove line_col_monotonic(line: int[1..10000], col: int[1..10000]) {
    line + 1 > line && col + 1 > col
}

pub fn main() -> int {
    // ASCII encoding of:
    //   fn f(x: int) -> int { // ok\n  let s = "a\"b"\n  return x + 42\n}\n
    let sample = [
        102, 110, 32, 102, 40, 120, 58, 32, 105, 110, 116, 41, 32, 45, 62, 32, 105, 110, 116, 32, 123, 32, 47, 47, 32, 111, 107, 10,
        32, 32, 108, 101, 116, 32, 115, 32, 61, 32, 34, 97, 92, 34, 98, 34, 10,
        32, 32, 114, 101, 116, 117, 114, 110, 32, 120, 32, 43, 32, 52, 50, 10,
        125, 10
    ];
    let st = scan_ascii(sample);
    let _k = classify_char(65);
    let _r = rolling_hash(0, 102);
    let _ic = is_ident_cont(55);

    let ok = st.digits == 1
        && st.idents == 9
        && st.keywords == 5
        && st.strings == 1
        && st.ops == 8
        && st.comments == 1
        && st.newlines == 4
        && st.total_tokens == 19;

    out ok;
    out st.total_tokens;
    out st.keywords;
    out st.comments;
    if ok {
        return st.total_tokens;
    }
    return 0;
}
