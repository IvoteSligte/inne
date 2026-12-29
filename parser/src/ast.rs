use crate::{Span, Spanned, StringSegment, SymbolId};

#[derive(Debug, Clone)]
pub struct Ast {
    pub stmts: Vec<Stmt>,
}

pub type Name = Spanned<SymbolId>;
pub type SpannedExpr = Spanned<Expr>;
pub type SpannedType = Spanned<Type>;

#[derive(Debug, Clone)]
pub struct Stmt {
    pub attrs: Vec<Attr>,
    pub kind: StmtKind,
}

impl std::ops::Deref for Stmt {
    type Target = StmtKind;

    fn deref(&self) -> &Self::Target {
        &self.kind
    }
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Import(Import),
    Func(Func),
    EnumStruct(EnumStruct),
    Global(Global),
    VarDef(VarDef),
    Expr(SpannedExpr),
    Assign(Assign),
    If(If),
    Match(Match),
    For(For),
    While(While),
    Loop(Loop),
    Break(Span),
    Continue(Span),
    Return(Spanned<Option<SpannedExpr>>),
}

pub type Block = Vec<Stmt>;

#[derive(Debug, Clone)]
pub struct Type {
    /// Uses `%tuple` to indicate tuple types.
    pub name: Name,
    pub generics: Vec<SpannedType>,
}

#[derive(Debug, Clone)]
pub struct Import {
    pub path: Spanned<Vec<Name>>,
    pub items: Vec<ImportItem>,
}

#[derive(Debug, Clone)]
pub struct ImportItem {
    pub name: Name,
    pub alias: Option<Name>,
}

#[derive(Debug, Clone)]
pub struct Func {
    pub name: Name,
    pub generics: Vec<Name>,
    pub params: Vec<Param>,
    pub return_type: Option<SpannedType>,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: Name,
    pub reference: Option<Span>,
    pub r#type: SpannedType,
}

#[derive(Debug, Clone)]
pub struct EnumStruct {
    pub name: Name,
    pub generics: Vec<Name>,
    pub fields: Vec<Field>,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: Name,
    pub r#type: SpannedType,
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub name: Name,
    pub payload: Option<SpannedType>,
}

#[derive(Debug, Clone)]
pub struct Global {
    pub name: Name,
    pub value: SpannedExpr,
}

#[derive(Debug, Clone)]
pub struct VarDef {
    pub name: Name,
    pub value: SpannedExpr,
}

#[derive(Debug, Clone)]
pub struct Attr {
    pub name: Name,
    pub args: Vec<Name>,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Binary(Binary),
    Unary(Unary),
    Call(Call),
    EmptyList(EmptyList),
    List(List),
    EmptyMap(EmptyMap),
    Map(Map),
    EnumStructLiteral(EnumStructLiteral),
    Member(Member),
    Index(Index),
    Range(Range),
    Var(SymbolId),
    Int(SymbolId),
    Bool(bool),
    Char(char),
    String(StringSegment),
    FormatString(FormatString),
}

#[derive(Debug, Clone)]
pub struct Binary {
    pub op: Spanned<BinaryOp>,
    pub left: Box<SpannedExpr>,
    pub right: Box<SpannedExpr>,
}

#[derive(Debug, Clone, Copy)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    NotEq,
    Lt,
    Gt,
    Leq,
    Geq,
    And,
    Or,
    // TODO: make Range a binary operator
}

#[derive(Debug, Clone)]
pub struct Unary {
    pub op: Spanned<UnaryOp>,
    pub expr: Box<SpannedExpr>,
}

#[derive(Debug, Clone, Copy)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone)]
pub struct Call {
    pub name: Name,
    pub args: Vec<SpannedExpr>,
}

#[derive(Debug, Clone)]
pub struct EmptyList {
    pub element_type: SpannedType,
}

#[derive(Debug, Clone)]
pub struct List {
    pub elements: Vec<SpannedExpr>,
}

#[derive(Debug, Clone)]
pub struct EmptyMap {
    pub key_type: SpannedType,
    pub value_type: SpannedType,
}

#[derive(Debug, Clone)]
pub struct Map {
    pub pairs: Vec<Pair>,
}

#[derive(Debug, Clone)]
pub struct Pair {
    pub key: SpannedExpr,
    pub value: SpannedExpr,
}

#[derive(Debug, Clone)]
pub struct EnumStructLiteral {
    pub name: Name,
    pub variant: Option<VariantLiteral>,
    pub fields: Vec<FieldLiteral>,
}

#[derive(Debug, Clone)]
pub struct FieldLiteral {
    pub name: Name,
    pub value: SpannedExpr,
}

#[derive(Debug, Clone)]
pub struct VariantLiteral {
    pub name: Name,
    pub payload: Option<Box<SpannedExpr>>,
}

#[derive(Debug, Clone)]
pub struct Member {
    pub expr: Box<SpannedExpr>,
    pub member: Name,
}

#[derive(Debug, Clone)]
pub struct Index {
    pub expr: Box<SpannedExpr>,
    pub index: Box<SpannedExpr>,
}

#[derive(Debug, Clone)]
pub struct Range {
    pub start: Box<SpannedExpr>,
    pub end: Box<SpannedExpr>,
}

#[derive(Debug, Clone)]
pub struct FormatString {
    pub segments: Vec<(Spanned<StringSegment>, SpannedExpr)>,
    pub end_text: Spanned<StringSegment>,
}

#[derive(Debug, Clone)]
pub struct Assign {
    pub op: Spanned<AssignOp>,
    pub target: SpannedExpr,
    pub value: SpannedExpr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

#[derive(Debug, Clone)]
pub struct If {
    pub cond: SpannedExpr,
    pub then: Block,
    pub else_ifs: Vec<(SpannedExpr, Block)>,
    pub r#else: Option<Block>,
}

#[derive(Debug, Clone)]
pub struct Match {
    pub expr: SpannedExpr,
    pub arms: Vec<MatchArm>,
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Variant { name: Name, payload: Option<Name> },
}

#[derive(Debug, Clone)]
pub struct For {
    pub var: Name,
    pub iter: SpannedExpr,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct While {
    pub cond: SpannedExpr,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct Loop {
    pub body: Block,
}

impl std::fmt::Display for Type {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { name, generics } = self;
        name.0.with(|str| f.write_str(str))?;
        if !generics.is_empty() {
            f.write_str("<")?;
            utils::write_comma_separated(f, generics.iter().map(|(generic, _)| generic))?;
            return f.write_str(">");
        }
        Ok(())
    }
}

impl std::fmt::Display for AssignOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AssignOp::Assign => "=",
            AssignOp::Add => "+=",
            AssignOp::Sub => "-=",
            AssignOp::Mul => "*=",
            AssignOp::Div => "/=",
            AssignOp::Mod => "%=",
        })
    }
}

impl std::fmt::Display for BinaryOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Mod => "%",
            BinaryOp::Eq => "==",
            BinaryOp::NotEq => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::Leq => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Geq => ">=",
            BinaryOp::And => "and",
            BinaryOp::Or => "or",
        })
    }
}

impl std::fmt::Display for UnaryOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            UnaryOp::Neg => "-",
            UnaryOp::Not => "not",
        })
    }
}
