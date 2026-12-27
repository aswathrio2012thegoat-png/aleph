use crate::span::{Diagnostic, Span};
use crate::units::Unit;

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    Int(i64, Option<(String, Unit, f64)>),
    Float(f64, Option<(String, Unit, f64)>),
    Str(String),
    Ident(String),

    // Keywords
    Fn,
    Let,
    Mut,
    Pub,
    Out,
    Type,
    Struct,
    Enum,
    Match,
    Import,
    If,
    Else,
    For,
    In,
    While,
    Return,
    Assert,
    Prove,
    Pre,
    Post,
    Inv,
    Decreases,
    Own,
    State,
    Action,
    On,
    True,
    False,
    And,
    Or,
    Not,

    // Domain keywords
    App,
    Web,
    Game,
    Mesh,
    Video,

    // Punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    ColonColon,
    Semi,
    Dot,
    DotDot,
    DotDotEq,
    Arrow,
    FatArrow,
    Pipe,
    Question,

    // Operators
    Plus,
    Minus,
    Star,
    Slash,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    Percent,
    Caret,
    Eq,
    EqEq,
    BangEq,
    Lt,
    Le,
    Gt,
    Ge,
    Bang,
    AmpAmp,
    PipePipe,

    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, Diagnostic> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut line = 1;
    let mut col = 1;
    let mut tokens = Vec::new();

    while i < bytes.len() {
        let ch = bytes[i] as char;

        // Whitespace
        if ch == ' ' || ch == '\t' || ch == '\r' {
            i += 1;
            col += 1;
            continue;
        }
        if ch == '\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }

        // Comments
        if ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
                col += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start_span = Span::new(line, col, i, i + 2);
            i += 2;
            col += 2;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    col += 2;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            if !closed {
                return Err(Diagnostic::error("E001", start_span, "unterminated block comment"));
            }
            continue;
        }

        let start = i;
        let start_line = line;
        let start_col = col;

        // Numbers (with optional unit suffix like 10m, 2.5s, 45deg, 800px, 60Hz)
        if ch.is_ascii_digit() {
            let mut is_float = false;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            if i < bytes.len() && bytes[i] == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                is_float = true;
                i += 1;
                col += 1;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                    col += 1;
                }
            }
            if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
                is_float = true;
                i += 1;
                col += 1;
                if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                    col += 1;
                }
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                    col += 1;
                }
            }
            let num_str: String = src[start..i].chars().filter(|c| *c != '_').collect();

            // Check optional unit suffix directly attached to number
            let unit_start = i;
            let mut unit_opt = None;
            if i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                    col += 1;
                }
                let suffix = &src[unit_start..i];
                if let Some((u, scale)) = Unit::from_suffix(suffix) {
                    unit_opt = Some((suffix.to_string(), u, scale));
                } else {
                    return Err(Diagnostic::error(
                        "E002",
                        Span::new(start_line, col, unit_start, i),
                        format!("unknown unit suffix '{}'", suffix),
                    ));
                }
            }

            let span = Span::new(start_line, start_col, start, i);
            if is_float {
                let val: f64 = num_str.parse().map_err(|_| {
                    Diagnostic::error("E003", span, format!("invalid float literal '{}'", num_str))
                })?;
                tokens.push(Token { kind: TokenKind::Float(val, unit_opt), span });
            } else {
                let val: i64 = num_str.parse().map_err(|_| {
                    Diagnostic::error("E003", span, format!("invalid integer literal '{}'", num_str))
                })?;
                tokens.push(Token { kind: TokenKind::Int(val, unit_opt), span });
            }
            continue;
        }

        // Strings
        if ch == '"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < bytes.len() {
                let c = src[i..].chars().next().unwrap();
                let clen = c.len_utf8();
                i += clen;
                if c == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                if c == '"' {
                    closed = true;
                    break;
                }
                if c == '\\' && i < bytes.len() {
                    let esc = src[i..].chars().next().unwrap();
                    i += esc.len_utf8();
                    col += 1;
                    match esc {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        'r' => s.push('\r'),
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        other => s.push(other),
                    }
                } else {
                    s.push(c);
                }
            }
            if !closed {
                return Err(Diagnostic::error(
                    "E004",
                    Span::new(start_line, start_col, start, i),
                    "unterminated string literal",
                ));
            }
            tokens.push(Token {
                kind: TokenKind::Str(s),
                span: Span::new(start_line, start_col, start, i),
            });
            continue;
        }

        // Identifiers & Keywords
        if ch.is_ascii_alphabetic() || ch == '_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            let word = &src[start..i];
            let kind = match word {
                "fn" => TokenKind::Fn,
                "let" => TokenKind::Let,
                "mut" => TokenKind::Mut,
                "pub" => TokenKind::Pub,
                "out" => TokenKind::Out,
                "type" => TokenKind::Type,
                "struct" => TokenKind::Struct,
                "enum" => TokenKind::Enum,
                "match" => TokenKind::Match,
                "import" => TokenKind::Import,
                "if" => TokenKind::If,
                "else" => TokenKind::Else,
                "for" => TokenKind::For,
                "in" => TokenKind::In,
                "while" => TokenKind::While,
                "return" => TokenKind::Return,
                "assert" => TokenKind::Assert,
                "prove" => TokenKind::Prove,
                "pre" => TokenKind::Pre,
                "post" => TokenKind::Post,
                "inv" => TokenKind::Inv,
                "decreases" => TokenKind::Decreases,
                "own" => TokenKind::Own,
                "state" => TokenKind::State,
                "action" => TokenKind::Action,
                "on" => TokenKind::On,
                "true" => TokenKind::True,
                "false" => TokenKind::False,
                "and" => TokenKind::And,
                "or" => TokenKind::Or,
                "not" => TokenKind::Not,
                "app" => TokenKind::App,
                "web" => TokenKind::Web,
                "game" => TokenKind::Game,
                "mesh" => TokenKind::Mesh,
                "video" => TokenKind::Video,
                _ => TokenKind::Ident(word.to_string()),
            };
            tokens.push(Token { kind, span: Span::new(start_line, start_col, start, i) });
            continue;
        }

        // Three-char operator `..=`
        if ch == '.'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'.'
            && bytes[i + 2] == b'='
        {
            i += 3;
            col += 3;
            tokens.push(Token { kind: TokenKind::DotDotEq, span: Span::new(start_line, start_col, start, i) });
            continue;
        }

        // Two-char operators
        let next = if i + 1 < bytes.len() { Some(bytes[i + 1] as char) } else { None };
        let two = match (ch, next) {
            ('.', Some('.')) => Some(TokenKind::DotDot),
            (':', Some(':')) => Some(TokenKind::ColonColon),
            ('+', Some('=')) => Some(TokenKind::PlusEq),
            ('-', Some('=')) => Some(TokenKind::MinusEq),
            ('*', Some('=')) => Some(TokenKind::StarEq),
            ('/', Some('=')) => Some(TokenKind::SlashEq),
            ('-', Some('>')) => Some(TokenKind::Arrow),
            ('=', Some('>')) => Some(TokenKind::FatArrow),
            ('=', Some('=')) => Some(TokenKind::EqEq),
            ('!', Some('=')) => Some(TokenKind::BangEq),
            ('<', Some('=')) => Some(TokenKind::Le),
            ('>', Some('=')) => Some(TokenKind::Ge),
            ('&', Some('&')) => Some(TokenKind::AmpAmp),
            ('|', Some('|')) => Some(TokenKind::PipePipe),
            _ => None,
        };
        if let Some(kind) = two {
            i += 2;
            col += 2;
            tokens.push(Token { kind, span: Span::new(start_line, start_col, start, i) });
            continue;
        }

        // Single-char tokens
        let kind = match ch {
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            ',' => TokenKind::Comma,
            ':' => TokenKind::Colon,
            ';' => TokenKind::Semi,
            '.' => TokenKind::Dot,
            '|' => TokenKind::Pipe,
            '?' => TokenKind::Question,
            '+' => TokenKind::Plus,
            '-' => TokenKind::Minus,
            '*' => TokenKind::Star,
            '/' => TokenKind::Slash,
            '%' => TokenKind::Percent,
            '^' => TokenKind::Caret,
            '=' => TokenKind::Eq,
            '<' => TokenKind::Lt,
            '>' => TokenKind::Gt,
            '!' => TokenKind::Bang,
            _ => {
                let bad = src[i..].chars().next().unwrap_or(ch);
                return Err(Diagnostic::error(
                    "E005",
                    Span::new(start_line, start_col, start, i + bad.len_utf8()),
                    format!("unexpected character '{}'", bad),
                ));
            }
        };
        i += 1;
        col += 1;
        tokens.push(Token { kind, span: Span::new(start_line, start_col, start, i) });
    }

    tokens.push(Token { kind: TokenKind::Eof, span: Span::new(line, col, i, i) });
    Ok(tokens)
}
