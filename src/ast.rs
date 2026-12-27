use crate::span::Span;
use crate::units::Unit;

#[derive(Debug, Clone)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone)]
pub enum Item {
    Fn(FnDecl),
    Prove(ProveDecl),
    TypeAlias(TypeAliasDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Import(ImportDecl),
    GlobalLet(LetStmt),
    Domain(DomainDecl),
}

#[derive(Debug, Clone)]
pub struct StructField {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub is_pub: bool,
    pub name: String,
    pub fields: Vec<StructField>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub name: String,
    pub payload: Vec<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub is_pub: bool,
    pub name: String,
    pub variants: Vec<EnumVariant>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImportDecl {
    pub path: String,
    pub alias: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeAliasDecl {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeExpr {
    pub kind: TypeKind,
    pub unit: Option<Unit>,
    pub unit_scale: Option<f64>,
    pub refine: Option<Refine>,
    pub owned: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypeKind {
    Int,
    Float,
    Bool,
    Str,
    UnitVoid,
    List(Box<TypeExpr>),
    Map(Box<TypeExpr>, Box<TypeExpr>),
    Option(Box<TypeExpr>),
    Result(Box<TypeExpr>, Box<TypeExpr>),
    Tuple(Vec<TypeExpr>),
    Named(String),
    Any,
}

#[derive(Debug, Clone)]
pub enum Refine {
    Range(Box<Expr>, Box<Expr>),
    Pred(String, Box<Expr>),
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub is_pub: bool,
    pub is_out: bool,
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub pres: Vec<Expr>,
    pub posts: Vec<Expr>,
    pub decreases: Option<Expr>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ProveDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub pres: Vec<Expr>,
    pub goal: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainKind {
    App,
    Web,
    Game,
    Mesh,
    Video,
}

impl DomainKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DomainKind::App => "app",
            DomainKind::Web => "web",
            DomainKind::Game => "game",
            DomainKind::Mesh => "mesh",
            DomainKind::Video => "video",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DomainDecl {
    pub kind: DomainKind,
    pub name: String,
    pub entries: Vec<DomainEntry>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum DomainEntry {
    State {
        name: String,
        ty: Option<TypeExpr>,
        init: Expr,
        span: Span,
    },
    Invariant {
        cond: Expr,
        span: Span,
    },
    Action {
        name: String,
        params: Vec<Param>,
        body: Block,
        span: Span,
    },
    Handler {
        event: String,
        params: Vec<Param>,
        body: Block,
        span: Span,
    },
    Prop {
        key: String,
        value: Expr,
        span: Span,
    },
    Node {
        name: String,
        label: Option<String>,
        args: Vec<NodeArg>,
        children: Vec<DomainEntry>,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub struct NodeArg {
    pub key: Option<String>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let(LetStmt),
    Assign {
        name: String,
        index: Option<Expr>,
        field: Option<String>,
        value: Expr,
        span: Span,
    },
    Assert {
        cond: Expr,
        msg: Option<String>,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Out {
        value: Expr,
        span: Span,
    },
    For {
        var: String,
        start: Expr,
        end: Expr,
        inclusive: bool,
        inv: Option<Expr>,
        body: Block,
        span: Span,
    },
    While {
        cond: Expr,
        inv: Option<Expr>,
        body: Block,
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub struct LetStmt {
    pub mutable: bool,
    pub is_out: bool,
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub init: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i64, Option<(Unit, f64)>),
    Float(f64, Option<(Unit, f64)>),
    Bool(bool),
    Str(String),
    Var(String),
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    StructInit {
        name: String,
        fields: Vec<(String, Expr)>,
    },
    VariantInit {
        enum_name: String,
        variant: String,
        args: Vec<Expr>,
    },
    Field {
        target: Box<Expr>,
        name: String,
    },
    Try(Box<Expr>),
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    NamedCall {
        name: String,
        args: Vec<NodeArg>,
    },
    Index {
        target: Box<Expr>,
        index: Box<Expr>,
    },
    Unary {
        op: UnOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    If {
        cond: Box<Expr>,
        then_br: Block,
        else_br: Option<Block>,
    },
    Block(Block),
    Range(Box<Expr>, Box<Expr>),
    RangeInclusive(Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pat: Pattern,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Wildcard,
    Bind(String),
    Int(i64),
    Bool(bool),
    Str(String),
    Tuple(Vec<Pattern>),
    Variant {
        enum_name: Option<String>,
        variant: String,
        args: Vec<Pattern>,
    },
    Struct {
        name: String,
        fields: Vec<(String, Pattern)>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Implies,
}

impl BinOp {
    pub fn as_str(&self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::Pow => "^",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
            BinOp::Implies => "=>",
        }
    }

    pub fn precedence(&self) -> u8 {
        match self {
            BinOp::Implies => 1,
            BinOp::Or => 2,
            BinOp::And => 3,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 4,
            BinOp::Add | BinOp::Sub => 5,
            BinOp::Mul | BinOp::Div | BinOp::Mod => 6,
            BinOp::Pow => 7,
        }
    }

    pub fn is_right_assoc(&self) -> bool {
        matches!(self, BinOp::Pow | BinOp::Implies)
    }
}
