use crate::ast::*;
use crate::lexer::{tokenize, Token, TokenKind};
use crate::span::{Diagnostic, Span};
use crate::units::Unit;

const MAX_PARSE_DEPTH: usize = 64;

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
    allow_struct_lit: bool,
}

pub fn parse(src: &str) -> Result<Program, Diagnostic> {
    let tokens = tokenize(src)?;
    let mut p = Parser { tokens, pos: 0, depth: 0, allow_struct_lit: true };
    p.parse_program()
}

impl Parser {
    fn enter_depth(&mut self, sp: Span) -> Result<(), Diagnostic> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            return Err(Diagnostic::error("E109", sp, "nesting depth limit exceeded (max 64)"));
        }
        Ok(())
    }
    fn exit_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }
    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_at(&self, offset: usize) -> &Token {
        self.tokens.get(self.pos + offset).unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn check(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn eat_semis(&mut self) {
        while self.eat(&TokenKind::Semi) {}
    }

    fn expect(&mut self, expected: TokenKind, msg: &str) -> Result<Token, Diagnostic> {
        if std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(&expected) {
            Ok(self.advance())
        } else {
            let t = self.peek();
            Err(Diagnostic::error(
                "E101",
                t.span,
                format!("expected {}, found {:?}", msg, t.kind),
            ))
        }
    }

    fn expect_ident(&mut self, msg: &str) -> Result<(String, Span), Diagnostic> {
        match &self.peek().kind {
            TokenKind::Ident(s) => {
                let s = s.clone();
                let sp = self.advance().span;
                Ok((s, sp))
            }
            // Allow domain/context words as names when clearly in identifier slot
            TokenKind::State => Ok(("state".into(), self.advance().span)),
            TokenKind::Action => Ok(("action".into(), self.advance().span)),
            TokenKind::Out => Ok(("out".into(), self.advance().span)),
            TokenKind::On => Ok(("on".into(), self.advance().span)),
            TokenKind::App => Ok(("app".into(), self.advance().span)),
            TokenKind::Web => Ok(("web".into(), self.advance().span)),
            TokenKind::Game => Ok(("game".into(), self.advance().span)),
            TokenKind::Mesh => Ok(("mesh".into(), self.advance().span)),
            TokenKind::Video => Ok(("video".into(), self.advance().span)),
            TokenKind::Inv => Ok(("inv".into(), self.advance().span)),
            TokenKind::Pre => Ok(("pre".into(), self.advance().span)),
            TokenKind::Post => Ok(("post".into(), self.advance().span)),
            TokenKind::Type => Ok(("type".into(), self.advance().span)),
            _ => {
                let t = self.peek();
                Err(Diagnostic::error(
                    "E102",
                    t.span,
                    format!("expected {}, found {:?}", msg, t.kind),
                ))
            }
        }
    }

    fn expect_str(&mut self, msg: &str) -> Result<(String, Span), Diagnostic> {
        match &self.peek().kind {
            TokenKind::Str(s) => {
                let s = s.clone();
                let sp = self.advance().span;
                Ok((s, sp))
            }
            _ => {
                let t = self.peek();
                Err(Diagnostic::error(
                    "E103",
                    t.span,
                    format!("expected {}, found {:?}", msg, t.kind),
                ))
            }
        }
    }

    fn parse_program(&mut self) -> Result<Program, Diagnostic> {
        let mut items = Vec::new();
        self.eat_semis();
        while !self.check(&TokenKind::Eof) {
            items.push(self.parse_item()?);
            self.eat_semis();
        }
        Ok(Program { items })
    }

    fn parse_item(&mut self) -> Result<Item, Diagnostic> {
        let mut is_pub = false;
        let mut is_out = false;
        while matches!(self.peek().kind, TokenKind::Pub | TokenKind::Out) {
            if self.eat(&TokenKind::Pub) {
                is_pub = true;
            } else if self.eat(&TokenKind::Out) {
                is_out = true;
            }
        }

        match &self.peek().kind {
            TokenKind::Fn => Ok(Item::Fn(self.parse_fn(is_pub, is_out)?)),
            TokenKind::Prove => Ok(Item::Prove(self.parse_prove()?)),
            TokenKind::Type => Ok(Item::TypeAlias(self.parse_type_alias()?)),
            TokenKind::Struct => Ok(Item::Struct(self.parse_struct(is_pub)?)),
            TokenKind::Enum => Ok(Item::Enum(self.parse_enum(is_pub)?)),
            TokenKind::Import => Ok(Item::Import(self.parse_import()?)),
            TokenKind::Let | TokenKind::Mut => Ok(Item::GlobalLet(self.parse_let(is_out)?)),
            TokenKind::App | TokenKind::Web | TokenKind::Game | TokenKind::Mesh | TokenKind::Video => {
                Ok(Item::Domain(self.parse_domain()?))
            }
            _ => {
                let t = self.peek();
                Err(Diagnostic::error(
                    "E104",
                    t.span,
                    format!("unexpected top-level token {:?}", t.kind),
                ))
            }
        }
    }

    fn parse_struct(&mut self, is_pub: bool) -> Result<StructDecl, Diagnostic> {
        let sp = self.expect(TokenKind::Struct, "'struct'")?.span;
        let (name, _) = self.expect_ident("struct name")?;
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut fields = Vec::new();
        self.eat_semis();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            let (fname, fsp) = self.expect_ident("field name")?;
            self.expect(TokenKind::Colon, "':'")?;
            let ty = self.parse_type()?;
            fields.push(StructField { name: fname, ty, span: fsp });
            if !self.eat(&TokenKind::Comma) {
                self.eat_semis();
            }
        }
        self.expect(TokenKind::RBrace, "'}'")?;
        Ok(StructDecl { is_pub, name, fields, span: sp })
    }

    fn parse_enum(&mut self, is_pub: bool) -> Result<EnumDecl, Diagnostic> {
        let sp = self.expect(TokenKind::Enum, "'enum'")?.span;
        let (name, _) = self.expect_ident("enum name")?;
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut variants = Vec::new();
        self.eat_semis();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            let (vname, vsp) = self.expect_ident("variant name")?;
            let mut payload = Vec::new();
            if self.eat(&TokenKind::LParen) {
                while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                    payload.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(TokenKind::RParen, "')'")?;
            }
            variants.push(EnumVariant { name: vname, payload, span: vsp });
            if !self.eat(&TokenKind::Comma) {
                self.eat_semis();
            }
        }
        self.expect(TokenKind::RBrace, "'}'")?;
        Ok(EnumDecl { is_pub, name, variants, span: sp })
    }

    fn parse_import(&mut self) -> Result<ImportDecl, Diagnostic> {
        let sp = self.expect(TokenKind::Import, "'import'")?.span;
        let (path, _) = match &self.peek().kind {
            TokenKind::Str(s) => {
                let s = s.clone();
                let s_sp = self.advance().span;
                (s, s_sp)
            }
            TokenKind::Ident(s) => {
                let s = s.clone();
                let s_sp = self.advance().span;
                (s, s_sp)
            }
            _ => {
                let t = self.peek();
                return Err(Diagnostic::error(
                    "E103",
                    t.span,
                    format!("expected module path string or identifier, found {:?}", t.kind),
                ));
            }
        };
        let alias = if let TokenKind::Ident(kw) = &self.peek().kind {
            if kw == "as" {
                self.advance();
                Some(self.expect_ident("module alias")?.0)
            } else {
                None
            }
        } else {
            None
        };
        Ok(ImportDecl { path, alias, span: sp })
    }

    fn parse_type_alias(&mut self) -> Result<TypeAliasDecl, Diagnostic> {
        let sp = self.expect(TokenKind::Type, "'type'")?.span;
        let (name, _) = self.expect_ident("type name")?;
        self.expect(TokenKind::Eq, "'='")?;
        let ty = self.parse_type()?;
        Ok(TypeAliasDecl { name, ty, span: sp })
    }

    fn parse_fn(&mut self, is_pub: bool, is_out: bool) -> Result<FnDecl, Diagnostic> {
        let sp = self.expect(TokenKind::Fn, "'fn'")?.span;
        let (name, _) = self.expect_ident("function name")?;
        let params = self.parse_params()?;
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let mut pres = Vec::new();
        let mut posts = Vec::new();
        let mut decreases = None;
        loop {
            if self.eat(&TokenKind::Pre) {
                pres.push(self.parse_expr(0)?);
            } else if self.eat(&TokenKind::Post) {
                posts.push(self.parse_expr(0)?);
            } else if self.eat(&TokenKind::Decreases) {
                decreases = Some(self.parse_expr(0)?);
            } else {
                break;
            }
        }
        let body = self.parse_block()?;
        Ok(FnDecl { is_pub, is_out, name, params, ret, pres, posts, decreases, body, span: sp })
    }

    fn parse_prove(&mut self) -> Result<ProveDecl, Diagnostic> {
        let sp = self.expect(TokenKind::Prove, "'prove'")?.span;
        let (name, _) = self.expect_ident("theorem name")?;
        let params = if self.check(&TokenKind::LParen) {
            self.parse_params()?
        } else {
            Vec::new()
        };
        let mut pres = Vec::new();
        while self.eat(&TokenKind::Pre) {
            pres.push(self.parse_expr(0)?);
        }
        let goal = if self.check(&TokenKind::LBrace) {
            let b = self.parse_block()?;
            if let Some(t) = b.tail {
                *t
            } else if let Some(Stmt::Expr { expr, .. }) = b.stmts.last() {
                expr.clone()
            } else {
                return Err(Diagnostic::error("E105", b.span, "prove block needs a boolean expression"));
            }
        } else {
            self.expect(TokenKind::Colon, "':' or '{'")?;
            self.parse_expr(0)?
        };
        Ok(ProveDecl { name, params, pres, goal, span: sp })
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, Diagnostic> {
        self.expect(TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        while !self.check(&TokenKind::RParen) {
            let (name, sp) = self.expect_ident("parameter name")?;
            let ty = if self.eat(&TokenKind::Colon) {
                self.parse_type()?
            } else {
                TypeExpr { kind: TypeKind::Any, unit: None, unit_scale: None, refine: None, owned: false, span: sp }
            };
            params.push(Param { name, ty, span: sp });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RParen, "')'")?;
        Ok(params)
    }

    fn parse_type(&mut self) -> Result<TypeExpr, Diagnostic> {
        let start = self.peek().span;
        let owned = self.eat(&TokenKind::Own);

        // Support refinement syntax: { x: int | x > 0 }
        if self.eat(&TokenKind::LBrace) {
            let (vname, _) = self.expect_ident("refinement variable")?;
            self.expect(TokenKind::Colon, "':'")?;
            let base = self.parse_type()?;
            self.expect(TokenKind::Pipe, "'|'")?;
            let pred = self.parse_expr(0)?;
            self.expect(TokenKind::RBrace, "'}'")?;
            return Ok(TypeExpr {
                kind: base.kind,
                unit: base.unit,
                unit_scale: base.unit_scale,
                refine: Some(Refine::Pred(vname, Box::new(pred))),
                owned,
                span: start,
            });
        }

        // Support tuple types `(int, str)`
        if self.eat(&TokenKind::LParen) {
            let mut elems = Vec::new();
            if !self.check(&TokenKind::RParen) {
                loop {
                    elems.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                    if self.check(&TokenKind::RParen) {
                        break;
                    }
                }
            }
            self.expect(TokenKind::RParen, "')'")?;
            let kind = if elems.len() == 1 {
                return Ok(elems.pop().unwrap());
            } else {
                TypeKind::Tuple(elems)
            };
            return Ok(TypeExpr { kind, unit: None, unit_scale: None, refine: None, owned, span: start });
        }

        let (base_name, sp) = self.expect_ident("type name")?;
        let kind = match base_name.as_str() {
            "int" | "i64" => TypeKind::Int,
            "float" | "f64" | "num" => TypeKind::Float,
            "bool" => TypeKind::Bool,
            "str" | "string" => TypeKind::Str,
            "void" => TypeKind::UnitVoid,
            "any" => TypeKind::Any,
            "list" => {
                self.expect(TokenKind::Lt, "'<'")?;
                let inner = self.parse_type()?;
                self.expect(TokenKind::Gt, "'>'")?;
                TypeKind::List(Box::new(inner))
            }
            "map" => {
                self.expect(TokenKind::Lt, "'<'")?;
                let k = self.parse_type()?;
                self.expect(TokenKind::Comma, "','")?;
                let v = self.parse_type()?;
                self.expect(TokenKind::Gt, "'>'")?;
                TypeKind::Map(Box::new(k), Box::new(v))
            }
            "Option" => {
                if self.eat(&TokenKind::Lt) {
                    let inner = self.parse_type()?;
                    self.expect(TokenKind::Gt, "'>'")?;
                    TypeKind::Option(Box::new(inner))
                } else {
                    TypeKind::Option(Box::new(TypeExpr {
                        kind: TypeKind::Any,
                        unit: None,
                        unit_scale: None,
                        refine: None,
                        owned: false,
                        span: sp,
                    }))
                }
            }
            "Result" => {
                if self.eat(&TokenKind::Lt) {
                    let ok_t = self.parse_type()?;
                    self.expect(TokenKind::Comma, "','")?;
                    let err_t = self.parse_type()?;
                    self.expect(TokenKind::Gt, "'>'")?;
                    TypeKind::Result(Box::new(ok_t), Box::new(err_t))
                } else {
                    TypeKind::Result(
                        Box::new(TypeExpr {
                            kind: TypeKind::Any,
                            unit: None,
                            unit_scale: None,
                            refine: None,
                            owned: false,
                            span: sp,
                        }),
                        Box::new(TypeExpr {
                            kind: TypeKind::Str,
                            unit: None,
                            unit_scale: None,
                            refine: None,
                            owned: false,
                            span: sp,
                        }),
                    )
                }
            }
            other => TypeKind::Named(other.to_string()),
        };

        // Optional range refinement [lo..hi] (also handles [0..] and [..100])
        let mut refine = self.try_parse_range_refine()?;

        // Optional unit before inline refinement: e.g. `float kg { m >= 0 }` or `float kg[0..100]`
        let mut unit_pair = self.try_parse_type_unit();

        if refine.is_none() {
            refine = self.try_parse_range_refine()?;
        }

        // Optional predicate refinement { x != 0 } (works with optional unit before or after!)
        if refine.is_none() && self.check(&TokenKind::LBrace) && self.looks_like_inline_refine() {
            self.advance(); // {
            let pred = self.parse_expr(0)?;
            self.expect(TokenKind::RBrace, "'}'")?;
            refine = Some(Refine::Pred("self".to_string(), Box::new(pred)));
        }

        // Optional unit after inline refinement: e.g. `float { m >= 0 } kg`
        if unit_pair.is_none() {
            unit_pair = self.try_parse_type_unit();
        }

        let (unit, unit_scale) = match unit_pair {
            Some((u, s)) => (Some(u), Some(s)),
            None => (None, None),
        };
        Ok(TypeExpr { kind, unit, unit_scale, refine, owned, span: sp })
    }

    fn try_parse_range_refine(&mut self) -> Result<Option<Refine>, Diagnostic> {
        if !self.eat(&TokenKind::LBracket) {
            return Ok(None);
        }
        let sp = self.peek().span;
        let (lo, hi) = if self.eat(&TokenKind::DotDot) {
            let hi_e = self.parse_expr(0)?;
            (Expr::new(ExprKind::Float(f64::NEG_INFINITY, None), sp), hi_e)
        } else {
            let first = self.parse_expr(0)?;
            match first.kind {
                ExprKind::Range(a, b) | ExprKind::RangeInclusive(a, b) => (*a, *b),
                _ => {
                    self.expect(TokenKind::DotDot, "'..'")?;
                    let hi_e = if self.check(&TokenKind::RBracket) {
                        Expr::new(ExprKind::Float(f64::INFINITY, None), sp)
                    } else {
                        self.parse_expr(0)?
                    };
                    (first, hi_e)
                }
            }
        };
        self.expect(TokenKind::RBracket, "']'")?;
        Ok(Some(Refine::Range(Box::new(lo), Box::new(hi))))
    }

    fn looks_like_inline_refine(&self) -> bool {
        let mut depth = 0usize;
        let mut idx = self.pos;
        while idx < self.tokens.len() {
            match self.tokens[idx].kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let mut k = idx + 1;
                        // Skip optional unit expression after `}` (e.g. `kg`, `m/s`, `m/s^2`)
                        while let Some(tok) = self.tokens.get(k) {
                            match &tok.kind {
                                TokenKind::Ident(s) if Unit::from_suffix(s).is_some() => k += 1,
                                TokenKind::Slash | TokenKind::Star | TokenKind::Caret | TokenKind::Minus => k += 1,
                                TokenKind::Int(_, None) => k += 1,
                                _ => break,
                            }
                        }
                        let next = self.tokens.get(k).map(|t| &t.kind);
                        return matches!(next, Some(TokenKind::Comma | TokenKind::RParen));
                    }
                }
                TokenKind::Semi | TokenKind::Return | TokenKind::Let | TokenKind::Mut | TokenKind::For | TokenKind::While => {
                    return false;
                }
                _ => {}
            }
            idx += 1;
        }
        false
    }

    fn try_parse_type_unit(&mut self) -> Option<(Unit, f64)> {
        let name = match &self.peek().kind {
            TokenKind::Ident(s) => s.clone(),
            _ => return None,
        };
        if Unit::from_suffix(&name).is_none() {
            return None;
        }
        let mut unit_str = name;
        self.advance();
        if self.eat(&TokenKind::Caret) {
            unit_str.push('^');
            if self.eat(&TokenKind::Minus) {
                unit_str.push('-');
            }
            if let TokenKind::Int(n, None) = self.peek().kind {
                unit_str.push_str(&n.to_string());
                self.advance();
            }
        }
        loop {
            if matches!(self.peek().kind, TokenKind::Slash | TokenKind::Star) {
                if let TokenKind::Ident(next_u) = &self.peek_at(1).kind {
                    if Unit::from_suffix(next_u).is_some() {
                        let op = if self.eat(&TokenKind::Slash) { '/' } else { self.advance(); '*' };
                        unit_str.push(op);
                        let n = match self.advance().kind {
                            TokenKind::Ident(s) => s,
                            _ => unreachable!(),
                        };
                        unit_str.push_str(&n);
                        if self.eat(&TokenKind::Caret) {
                            unit_str.push('^');
                            if self.eat(&TokenKind::Minus) {
                                unit_str.push('-');
                            }
                            if let TokenKind::Int(k, None) = self.peek().kind {
                                unit_str.push_str(&k.to_string());
                                self.advance();
                            }
                        }
                        continue;
                    }
                }
            }
            break;
        }
        Unit::parse_expr_with_scale(&unit_str)
    }

    fn parse_domain(&mut self) -> Result<DomainDecl, Diagnostic> {
        let tok = self.advance();
        let kind = match tok.kind {
            TokenKind::App => DomainKind::App,
            TokenKind::Web => DomainKind::Web,
            TokenKind::Game => DomainKind::Game,
            TokenKind::Mesh => DomainKind::Mesh,
            TokenKind::Video => DomainKind::Video,
            _ => unreachable!(),
        };
        let (name, _) = if matches!(self.peek().kind, TokenKind::Str(_)) {
            self.expect_str("domain title")?
        } else {
            self.expect_ident("domain name")?
        };
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut entries = Vec::new();
        self.eat_semis();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            entries.push(self.parse_domain_entry()?);
            self.eat_semis();
        }
        self.expect(TokenKind::RBrace, "'}'")?;
        Ok(DomainDecl { kind, name, entries, span: tok.span })
    }

    fn parse_domain_entry(&mut self) -> Result<DomainEntry, Diagnostic> {
        match &self.peek().kind {
            TokenKind::State => {
                let sp = self.advance().span;
                let (name, _) = self.expect_ident("state variable name")?;
                let ty = if self.eat(&TokenKind::Colon) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.expect(TokenKind::Eq, "'='")?;
                let init = self.parse_expr(0)?;
                Ok(DomainEntry::State { name, ty, init, span: sp })
            }
            TokenKind::Inv => {
                let sp = self.advance().span;
                let cond = self.parse_expr(0)?;
                Ok(DomainEntry::Invariant { cond, span: sp })
            }
            TokenKind::Action => {
                let sp = self.advance().span;
                let (name, _) = self.expect_ident("action name")?;
                let params = self.parse_params()?;
                let body = self.parse_block()?;
                Ok(DomainEntry::Action { name, params, body, span: sp })
            }
            TokenKind::On => {
                let sp = self.advance().span;
                let (event, _) = self.expect_ident("event name")?;
                let params = if self.check(&TokenKind::LParen) {
                    self.parse_params()?
                } else {
                    Vec::new()
                };
                let body = self.parse_block()?;
                Ok(DomainEntry::Handler { event, params, body, span: sp })
            }
            _ => {
                let (name, sp) = self.expect_ident("property or node name")?;
                // Property: `key: expr`
                if self.eat(&TokenKind::Colon) {
                    let value = self.parse_expr(0)?;
                    return Ok(DomainEntry::Prop { key: name, value, span: sp });
                }

                // Node with optional label (`clip "intro"` or `track main`) and optional args
                let mut label = None;
                if let TokenKind::Str(s) = &self.peek().kind {
                    label = Some(s.clone());
                    self.advance();
                } else if name == "track" || name == "entity" || name == "layer" {
                    if let TokenKind::Ident(s) = &self.peek().kind {
                        label = Some(s.clone());
                        self.advance();
                    }
                }

                let mut args = Vec::new();
                // Support `from X to Y` natural clip range clause
                if let TokenKind::Ident(kw) = &self.peek().kind {
                    if kw == "from" {
                        let ksp = self.advance().span;
                        let v = self.parse_expr(0)?;
                        args.push(NodeArg { key: Some("from".into()), value: v, span: ksp });
                        if let TokenKind::Ident(kw2) = &self.peek().kind {
                            if kw2 == "to" {
                                let ksp2 = self.advance().span;
                                let v2 = self.parse_expr(0)?;
                                args.push(NodeArg { key: Some("to".into()), value: v2, span: ksp2 });
                            }
                        }
                    }
                }

                if self.check(&TokenKind::LParen) {
                    let call_args = self.parse_node_args()?;
                    args.extend(call_args);
                }

                let mut children = Vec::new();
                if self.eat(&TokenKind::LBrace) {
                    self.eat_semis();
                    while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
                        children.push(self.parse_domain_entry()?);
                        self.eat_semis();
                    }
                    self.expect(TokenKind::RBrace, "'}'")?;
                }

                Ok(DomainEntry::Node { name, label, args, children, span: sp })
            }
        }
    }

    fn parse_node_args(&mut self) -> Result<Vec<NodeArg>, Diagnostic> {
        self.expect(TokenKind::LParen, "'('")?;
        let mut args = Vec::new();
        while !self.check(&TokenKind::RParen) {
            let sp = self.peek().span;
            let key = if self.is_named_arg() {
                let (k, _) = self.expect_ident("argument name")?;
                self.expect(TokenKind::Colon, "':'")?;
                Some(k)
            } else {
                None
            };
            let value = self.parse_expr(0)?;
            args.push(NodeArg { key, value, span: sp });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RParen, "')'")?;
        Ok(args)
    }

    fn is_named_arg(&self) -> bool {
        let is_id = matches!(
            self.peek().kind,
            TokenKind::Ident(_)
                | TokenKind::State
                | TokenKind::Action
                | TokenKind::Out
                | TokenKind::On
                | TokenKind::Type
                | TokenKind::App
                | TokenKind::Web
                | TokenKind::Game
                | TokenKind::Mesh
                | TokenKind::Video
        );
        is_id && matches!(self.peek_at(1).kind, TokenKind::Colon)
    }

    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        let sp = self.expect(TokenKind::LBrace, "'{'")?.span;
        self.enter_depth(sp)?;
        let mut stmts = Vec::new();
        let mut tail = None;
        self.eat_semis();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            let stmt = self.parse_stmt()?;
            let had_semi = self.eat(&TokenKind::Semi);
            self.eat_semis();
            if self.check(&TokenKind::RBrace) && !had_semi {
                if let Stmt::Expr { expr, .. } = stmt {
                    tail = Some(Box::new(expr));
                    break;
                }
            }
            stmts.push(stmt);
        }
        self.expect(TokenKind::RBrace, "'}'")?;
        self.exit_depth();
        Ok(Block { stmts, tail, span: sp })
    }

    fn parse_let(&mut self, is_out: bool) -> Result<LetStmt, Diagnostic> {
        let sp = self.peek().span;
        let mut mutable = false;
        if self.eat(&TokenKind::Let) {
            if self.eat(&TokenKind::Mut) {
                mutable = true;
            }
        } else if self.eat(&TokenKind::Mut) {
            mutable = true;
        }
        let (name, _) = self.expect_ident("variable name")?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(TokenKind::Eq, "'='")?;
        let init = self.parse_expr(0)?;
        Ok(LetStmt { mutable, is_out, name, ty, init, span: sp })
    }

    fn parse_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        match &self.peek().kind {
            TokenKind::Out => {
                let sp = self.advance().span;
                if matches!(self.peek().kind, TokenKind::Let | TokenKind::Mut) {
                    Ok(Stmt::Let(self.parse_let(true)?))
                } else {
                    let value = self.parse_expr(0)?;
                    Ok(Stmt::Out { value, span: sp })
                }
            }
            TokenKind::Let | TokenKind::Mut => Ok(Stmt::Let(self.parse_let(false)?)),
            TokenKind::Assert => {
                let sp = self.advance().span;
                let cond = self.parse_expr(0)?;
                let msg = if self.eat(&TokenKind::Comma) {
                    Some(self.expect_str("assert message")?.0)
                } else {
                    None
                };
                Ok(Stmt::Assert { cond, msg, span: sp })
            }
            TokenKind::Return => {
                let sp = self.advance().span;
                let value = if matches!(self.peek().kind, TokenKind::Semi | TokenKind::RBrace | TokenKind::Eof) {
                    None
                } else {
                    Some(self.parse_expr(0)?)
                };
                Ok(Stmt::Return { value, span: sp })
            }
            TokenKind::For => {
                let sp = self.advance().span;
                let (var, _) = self.expect_ident("loop variable")?;
                self.expect(TokenKind::In, "'in'")?;
                let saved = self.allow_struct_lit;
                self.allow_struct_lit = false;
                let first_res = self.parse_expr(0);
                let first = match first_res {
                    Ok(e) => e,
                    Err(err) => {
                        self.allow_struct_lit = saved;
                        return Err(err);
                    }
                };
                let pair_res = match first.kind {
                    ExprKind::Range(a, b) => Ok((*a, *b, false)),
                    ExprKind::RangeInclusive(a, b) => Ok((*a, *b, true)),
                    _ => {
                        if self.eat(&TokenKind::DotDotEq) {
                            self.parse_expr(0).map(|b| (first, b, true))
                        } else {
                            self.expect(TokenKind::DotDot, "'..' or '..='")
                                .and_then(|_| self.parse_expr(0).map(|b| (first, b, false)))
                        }
                    }
                };
                let (start, end, inclusive) = match pair_res {
                    Ok(t) => t,
                    Err(err) => {
                        self.allow_struct_lit = saved;
                        return Err(err);
                    }
                };
                let inv = if self.eat(&TokenKind::Inv) {
                    let r = self.parse_expr(0);
                    self.allow_struct_lit = saved;
                    Some(r?)
                } else {
                    self.allow_struct_lit = saved;
                    None
                };
                let body = self.parse_block()?;
                Ok(Stmt::For { var, start, end, inclusive, inv, body, span: sp })
            }
            TokenKind::While => {
                let sp = self.advance().span;
                let saved = self.allow_struct_lit;
                self.allow_struct_lit = false;
                let cond_res = self.parse_expr(0);
                let cond = match cond_res {
                    Ok(c) => c,
                    Err(err) => {
                        self.allow_struct_lit = saved;
                        return Err(err);
                    }
                };
                let inv = if self.eat(&TokenKind::Inv) {
                    let r = self.parse_expr(0);
                    self.allow_struct_lit = saved;
                    Some(r?)
                } else {
                    self.allow_struct_lit = saved;
                    None
                };
                let body = self.parse_block()?;
                Ok(Stmt::While { cond, inv, body, span: sp })
            }
            _ => {
                // Check direct assignment `x = expr` and compound assignments `x += expr`, `-=`, `*=`, `/=`
                if let TokenKind::Ident(_) = &self.peek().kind {
                    let cop = match self.peek_at(1).kind {
                        TokenKind::Eq => Some(None),
                        TokenKind::PlusEq => Some(Some(BinOp::Add)),
                        TokenKind::MinusEq => Some(Some(BinOp::Sub)),
                        TokenKind::StarEq => Some(Some(BinOp::Mul)),
                        TokenKind::SlashEq => Some(Some(BinOp::Div)),
                        _ => None,
                    };
                    if let Some(op_opt) = cop {
                        let (name, sp) = self.expect_ident("variable")?;
                        self.advance(); // op
                        let rhs = self.parse_expr(0)?;
                        let value = match op_opt {
                            None => rhs,
                            Some(bop) => Expr::new(
                                ExprKind::Binary {
                                    op: bop,
                                    lhs: Box::new(Expr::new(ExprKind::Var(name.clone()), sp)),
                                    rhs: Box::new(rhs),
                                },
                                sp,
                            ),
                        };
                        return Ok(Stmt::Assign { name, index: None, field: None, value, span: sp });
                    }
                }
                let expr = self.parse_expr(0)?;
                let sp = expr.span;
                let compound_op = match self.peek().kind {
                    TokenKind::Eq => {
                        self.advance();
                        Some(None)
                    }
                    TokenKind::PlusEq => {
                        self.advance();
                        Some(Some(BinOp::Add))
                    }
                    TokenKind::MinusEq => {
                        self.advance();
                        Some(Some(BinOp::Sub))
                    }
                    TokenKind::StarEq => {
                        self.advance();
                        Some(Some(BinOp::Mul))
                    }
                    TokenKind::SlashEq => {
                        self.advance();
                        Some(Some(BinOp::Div))
                    }
                    _ => None,
                };
                if let Some(op_opt) = compound_op {
                    let rhs = self.parse_expr(0)?;
                    let value = match op_opt {
                        None => rhs,
                        Some(bop) => Expr::new(
                            ExprKind::Binary {
                                op: bop,
                                lhs: Box::new(expr.clone()),
                                rhs: Box::new(rhs),
                            },
                            sp,
                        ),
                    };
                    match expr.kind {
                        ExprKind::Var(name) => {
                            return Ok(Stmt::Assign { name, index: None, field: None, value, span: sp });
                        }
                        ExprKind::Index { target, index } => {
                            if let ExprKind::Var(name) = target.kind {
                                return Ok(Stmt::Assign { name, index: Some(*index), field: None, value, span: sp });
                            }
                        }
                        ExprKind::Field { target, name: field } => {
                            if let ExprKind::Var(name) = target.kind {
                                return Ok(Stmt::Assign { name, index: None, field: Some(field), value, span: sp });
                            }
                        }
                        _ => {}
                    }
                    return Err(Diagnostic::error("E106", sp, "invalid assignment target"));
                }
                Ok(Stmt::Expr { expr, span: sp })
            }
        }
    }

    fn parse_expr(&mut self, min_prec: u8) -> Result<Expr, Diagnostic> {
        let start_sp = self.peek().span;
        self.enter_depth(start_sp)?;
        let mut lhs = self.parse_prefix()?;
        let mut chain_len = 0usize;

        loop {
            chain_len += 1;
            if chain_len > MAX_PARSE_DEPTH {
                self.exit_depth();
                return Err(Diagnostic::error("E109", self.peek().span, "expression chain depth limit exceeded (max 128)"));
            }
            // Range operators `..` and `..=`
            if min_prec == 0 && self.check(&TokenKind::DotDotEq) {
                let sp = self.advance().span;
                let rhs = self.parse_expr(1)?;
                lhs = Expr::new(ExprKind::RangeInclusive(Box::new(lhs), Box::new(rhs)), sp);
                continue;
            }
            if min_prec == 0 && self.check(&TokenKind::DotDot) {
                let sp = self.advance().span;
                let rhs = self.parse_expr(1)?;
                lhs = Expr::new(ExprKind::Range(Box::new(lhs), Box::new(rhs)), sp);
                continue;
            }

            // Sculta-Pipe operator `|`: `a | f(b, c)` => `f(a, b, c)` and `a | f` => `f(a)`
            if min_prec <= 1 && self.check(&TokenKind::Pipe) {
                let pipe_sp = self.advance().span;
                let (op_name, _) = self.expect_ident("pipe target function/operation name")?;
                let mut args = vec![NodeArg { key: None, value: lhs, span: pipe_sp }];
                if self.check(&TokenKind::LParen) {
                    let extra = self.parse_node_args()?;
                    args.extend(extra);
                }
                lhs = Expr::new(ExprKind::NamedCall { name: op_name, args }, pipe_sp);
                continue;
            }

            let op = match self.peek().kind {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Mod,
                TokenKind::Caret => BinOp::Pow,
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::BangEq => BinOp::Ne,
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Le => BinOp::Le,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::Ge => BinOp::Ge,
                TokenKind::AmpAmp | TokenKind::And => BinOp::And,
                TokenKind::PipePipe | TokenKind::Or => BinOp::Or,
                TokenKind::FatArrow => BinOp::Implies,
                _ => break,
            };

            let prec = op.precedence();
            if prec < min_prec {
                break;
            }
            let op_sp = self.advance().span;
            let next_min = if op.is_right_assoc() { prec } else { prec + 1 };
            let rhs = self.parse_expr(next_min)?;
            lhs = Expr::new(ExprKind::Binary { op, lhs: Box::new(lhs), rhs: Box::new(rhs) }, op_sp);
        }

        self.exit_depth();
        Ok(lhs)
    }

    fn parse_prefix(&mut self) -> Result<Expr, Diagnostic> {
        let tok = self.peek().clone();
        let expr = match tok.kind {
            TokenKind::Minus => {
                self.advance();
                let inner = self.parse_expr(6)?; // looser than ^ so -x^2 == -(x^2)
                Expr::new(ExprKind::Unary { op: UnOp::Neg, expr: Box::new(inner) }, tok.span)
            }
            TokenKind::Bang | TokenKind::Not => {
                self.advance();
                let inner = self.parse_expr(6)?;
                Expr::new(ExprKind::Unary { op: UnOp::Not, expr: Box::new(inner) }, tok.span)
            }
            TokenKind::Int(v, ref u) => {
                self.advance();
                Expr::new(ExprKind::Int(v, u.as_ref().map(|(_, unit, s)| (*unit, *s))), tok.span)
            }
            TokenKind::Float(v, ref u) => {
                self.advance();
                Expr::new(ExprKind::Float(v, u.as_ref().map(|(_, unit, s)| (*unit, *s))), tok.span)
            }
            TokenKind::True => {
                self.advance();
                Expr::new(ExprKind::Bool(true), tok.span)
            }
            TokenKind::False => {
                self.advance();
                Expr::new(ExprKind::Bool(false), tok.span)
            }
            TokenKind::Str(s) => {
                self.advance();
                Expr::new(ExprKind::Str(s), tok.span)
            }
            TokenKind::LParen => self.parse_paren_expr(tok.span)?,
            TokenKind::LBracket => self.parse_list_expr(tok.span)?,
            TokenKind::If => self.parse_if_expr(tok.span)?,
            TokenKind::Match => self.parse_match()?,
            TokenKind::LBrace => {
                if self.looks_like_map_lit() {
                    let entries = self.parse_map_entries()?;
                    Expr::new(ExprKind::Map(entries), tok.span)
                } else {
                    let b = self.parse_block()?;
                    Expr::new(ExprKind::Block(b), tok.span)
                }
            }
            TokenKind::Ident(name) => self.parse_ident_expr(name, tok.span)?,
            _ => {
                return Err(Diagnostic::error(
                    "E107",
                    tok.span,
                    format!("expected expression, found {:?}", tok.kind),
                ));
            }
        };

        self.parse_postfix(expr)
    }

    #[inline(never)]
    fn parse_paren_expr(&mut self, sp: Span) -> Result<Expr, Diagnostic> {
        self.advance();
        if self.eat(&TokenKind::RParen) {
            return Ok(Expr::new(ExprKind::Tuple(Vec::new()), sp));
        }
        let first = self.parse_expr(0)?;
        if self.eat(&TokenKind::Comma) {
            let mut elems = vec![first];
            while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                elems.push(self.parse_expr(0)?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(TokenKind::RParen, "')'")?;
            Ok(Expr::new(ExprKind::Tuple(elems), sp))
        } else {
            self.expect(TokenKind::RParen, "')'")?;
            Ok(first)
        }
    }

    #[inline(never)]
    fn parse_list_expr(&mut self, sp: Span) -> Result<Expr, Diagnostic> {
        self.advance();
        let mut elems = Vec::new();
        while !self.check(&TokenKind::RBracket) {
            elems.push(self.parse_expr(0)?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RBracket, "']'")?;
        Ok(Expr::new(ExprKind::List(elems), sp))
    }

    #[inline(never)]
    fn parse_if_expr(&mut self, sp: Span) -> Result<Expr, Diagnostic> {
        self.advance();
        let saved = self.allow_struct_lit;
        self.allow_struct_lit = false;
        let cond_res = self.parse_expr(0);
        self.allow_struct_lit = saved;
        let cond = cond_res?;
        let then_br = self.parse_block()?;
        let else_br = if self.eat(&TokenKind::Else) {
            if self.check(&TokenKind::If) {
                let e_sp = self.peek().span;
                self.enter_depth(e_sp)?;
                let nested = self.parse_prefix();
                self.exit_depth();
                Some(Block { stmts: Vec::new(), tail: Some(Box::new(nested?)), span: e_sp })
            } else {
                Some(self.parse_block()?)
            }
        } else {
            None
        };
        Ok(Expr::new(ExprKind::If { cond: Box::new(cond), then_br, else_br }, sp))
    }

    #[inline(never)]
    fn parse_ident_expr(&mut self, name: String, sp: Span) -> Result<Expr, Diagnostic> {
        self.advance();
        if self.eat(&TokenKind::ColonColon) {
            let (variant, _) = self.expect_ident("enum variant name")?;
            let args = if self.eat(&TokenKind::LParen) {
                let mut vs = Vec::new();
                while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                    vs.push(self.parse_expr(0)?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(TokenKind::RParen, "')'")?;
                vs
            } else {
                Vec::new()
            };
            Ok(Expr::new(ExprKind::VariantInit { enum_name: name, variant, args }, sp))
        } else if name == "map" && self.check(&TokenKind::LBrace) {
            let entries = self.parse_map_entries()?;
            Ok(Expr::new(ExprKind::Map(entries), sp))
        } else if self.allow_struct_lit
            && name.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false)
            && self.looks_like_struct_lit()
        {
            let fields = self.parse_struct_fields()?;
            Ok(Expr::new(ExprKind::StructInit { name, fields }, sp))
        } else if self.check(&TokenKind::LParen) {
            let args = self.parse_node_args()?;
            Ok(Expr::new(ExprKind::NamedCall { name, args }, sp))
        } else {
            Ok(Expr::new(ExprKind::Var(name), sp))
        }
    }

    #[inline(never)]
    fn parse_postfix(&mut self, mut expr: Expr) -> Result<Expr, Diagnostic> {
        loop {
            if self.eat(&TokenKind::LBracket) {
                let idx = self.parse_expr(0)?;
                self.expect(TokenKind::RBracket, "']'")?;
                let sp = expr.span;
                expr = Expr::new(ExprKind::Index { target: Box::new(expr), index: Box::new(idx) }, sp);
            } else if self.eat(&TokenKind::Dot) {
                let sp = expr.span;
                if let TokenKind::Int(idx, None) = self.peek().kind {
                    self.advance();
                    expr = Expr::new(ExprKind::Field { target: Box::new(expr), name: idx.to_string() }, sp);
                } else {
                    let (field_name, fsp) = self.expect_ident("field or method name")?;
                    if self.check(&TokenKind::LParen) {
                        let mut args = vec![NodeArg { key: None, value: expr, span: fsp }];
                        let extra = self.parse_node_args()?;
                        args.extend(extra);
                        expr = Expr::new(ExprKind::NamedCall { name: field_name, args }, sp);
                    } else {
                        expr = Expr::new(ExprKind::Field { target: Box::new(expr), name: field_name }, sp);
                    }
                }
            } else if self.eat(&TokenKind::Question) {
                let sp = expr.span;
                expr = Expr::new(ExprKind::Try(Box::new(expr)), sp);
            } else {
                break;
            }
        }
        Ok(expr)
    }

    #[inline(never)]
    fn looks_like_map_lit(&self) -> bool {
        matches!(self.peek().kind, TokenKind::LBrace)
            && matches!(
                self.peek_at(1).kind,
                TokenKind::Str(_) | TokenKind::Int(_, None) | TokenKind::True | TokenKind::False | TokenKind::Ident(_)
            )
            && matches!(self.peek_at(2).kind, TokenKind::Colon)
    }

    #[inline(never)]
    fn looks_like_struct_lit(&self) -> bool {
        if !matches!(self.peek().kind, TokenKind::LBrace) {
            return false;
        }
        matches!(self.peek_at(1).kind, TokenKind::RBrace)
            || (matches!(self.peek_at(1).kind, TokenKind::Ident(_))
                && matches!(self.peek_at(2).kind, TokenKind::Colon))
    }

    #[inline(never)]
    fn parse_map_entries(&mut self) -> Result<Vec<(Expr, Expr)>, Diagnostic> {
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut entries = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            let k = self.parse_expr(0)?;
            self.expect(TokenKind::Colon, "':'")?;
            let v = self.parse_expr(0)?;
            entries.push((k, v));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RBrace, "'}'")?;
        Ok(entries)
    }

    #[inline(never)]
    fn parse_struct_fields(&mut self) -> Result<Vec<(String, Expr)>, Diagnostic> {
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut fields = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            let (fname, _) = self.expect_ident("field name")?;
            let val = if self.eat(&TokenKind::Colon) {
                self.parse_expr(0)?
            } else {
                Expr::new(ExprKind::Var(fname.clone()), self.peek().span)
            };
            fields.push((fname, val));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RBrace, "'}'")?;
        Ok(fields)
    }

    #[inline(never)]
    fn parse_match(&mut self) -> Result<Expr, Diagnostic> {
        let sp = self.expect(TokenKind::Match, "'match'")?.span;
        let saved = self.allow_struct_lit;
        self.allow_struct_lit = false;
        let scrut_res = self.parse_expr(0);
        self.allow_struct_lit = saved;
        let scrutinee = scrut_res?;
        self.expect(TokenKind::LBrace, "'{'")?;
        let mut arms = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
            let arm_sp = self.peek().span;
            let pat = self.parse_pattern()?;
            self.expect(TokenKind::FatArrow, "'=>'")?;
            let body = if self.check(&TokenKind::LBrace) && !self.looks_like_map_lit() {
                Expr::new(ExprKind::Block(self.parse_block()?), self.peek().span)
            } else {
                self.parse_expr(0)?
            };
            arms.push(MatchArm { pat, body, span: arm_sp });
            if !self.eat(&TokenKind::Comma) {
                self.eat_semis();
            }
        }
        self.expect(TokenKind::RBrace, "'}'")?;
        Ok(Expr::new(ExprKind::Match { scrutinee: Box::new(scrutinee), arms }, sp))
    }

    #[inline(never)]
    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int(v, None) => {
                self.advance();
                Ok(Pattern::Int(v))
            }
            TokenKind::Minus => {
                self.advance();
                if let TokenKind::Int(v, None) = self.peek().kind {
                    self.advance();
                    Ok(Pattern::Int(-v))
                } else {
                    Err(Diagnostic::error("E107", tok.span, "expected integer after '-' in pattern"))
                }
            }
            TokenKind::True => {
                self.advance();
                Ok(Pattern::Bool(true))
            }
            TokenKind::False => {
                self.advance();
                Ok(Pattern::Bool(false))
            }
            TokenKind::Str(s) => {
                self.advance();
                Ok(Pattern::Str(s))
            }
            TokenKind::LParen => {
                self.advance();
                let mut ps = Vec::new();
                while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                    ps.push(self.parse_pattern()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(TokenKind::RParen, "')'")?;
                Ok(Pattern::Tuple(ps))
            }
            TokenKind::Ident(name) => {
                self.advance();
                if name == "_" {
                    return Ok(Pattern::Wildcard);
                }
                if self.eat(&TokenKind::ColonColon) {
                    let (variant, _) = self.expect_ident("variant name")?;
                    let mut args = Vec::new();
                    if self.eat(&TokenKind::LParen) {
                        while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                            args.push(self.parse_pattern()?);
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                        self.expect(TokenKind::RParen, "')'")?;
                    }
                    Ok(Pattern::Variant { enum_name: Some(name), variant, args })
                } else if self.eat(&TokenKind::LParen) {
                    let mut args = Vec::new();
                    while !self.check(&TokenKind::RParen) && !self.check(&TokenKind::Eof) {
                        args.push(self.parse_pattern()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(TokenKind::RParen, "')'")?;
                    Ok(Pattern::Variant { enum_name: None, variant: name, args })
                } else if name.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false)
                    && self.check(&TokenKind::LBrace)
                {
                    self.advance(); // {
                    let mut fields = Vec::new();
                    while !self.check(&TokenKind::RBrace) && !self.check(&TokenKind::Eof) {
                        let (fname, _) = self.expect_ident("field name")?;
                        let fpat = if self.eat(&TokenKind::Colon) {
                            self.parse_pattern()?
                        } else {
                            Pattern::Bind(fname.clone())
                        };
                        fields.push((fname, fpat));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(TokenKind::RBrace, "'}'")?;
                    Ok(Pattern::Struct { name, fields })
                } else if matches!(name.as_str(), "None") {
                    Ok(Pattern::Variant { enum_name: Some("Option".into()), variant: "None".into(), args: Vec::new() })
                } else {
                    Ok(Pattern::Bind(name))
                }
            }
            _ => Err(Diagnostic::error("E107", tok.span, format!("expected pattern, found {:?}", tok.kind))),
        }
    }
}
