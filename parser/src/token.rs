use Token::*;

use crate::{SymbolId, escaped_byte_to_char};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    // Keywords
    Func,
    Var,
    Global,
    If,
    Else,
    Match,
    For,
    While,
    Loop,
    Break,
    Continue,
    Return,
    In,
    Import,
    Use,
    Type,
    Ref,
    To,
    As,
    Alias,
    // Tokens with stored data
    Ident(SymbolId),
    Int(SymbolId),
    Bool(bool),
    Char(char),
    String(StringSegment),       // "text"
    StringStart(StringSegment),  // "text{
    StringMiddle(StringSegment), // }text{
    StringEnd(StringSegment),    // }text"
    Comment(SymbolId),
    // Unary and Binary Operators
    Plus,
    Minus, // Unary+Binary
    Star,
    Slash,
    Percent,
    LAngleEq,
    RAngleEq,
    EqEq,
    BangEq,
    Not, // Unary
    And,
    Or,
    // Assignment Operators
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    // Delimiters
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LAngle, // Also an operator
    RAngle, // Also an operator
    // Punctuation
    Dot,
    Comma,
    Arrow,
    Colon,
    ColonColon,
    At,
    Hashtag,
    Dollar,
    // Special
    Newline,
}

impl Token {
    pub fn is_keyword(self) -> bool {
        matches!(
            self,
            Func | Var
                | Global
                | If
                | Else
                | Match
                | For
                | While
                | Loop
                | Break
                | Continue
                | Return
                | In
                | Import
                | Use
                | Type
                | Ref
                | And
                | Or
                | Not
                | To
                | As
                | Alias
        )
    }

    pub fn is_operator(&self) -> bool {
        matches!(
            self,
            Plus | Minus
                | Star
                | Slash
                | Percent
                | LAngleEq
                | RAngleEq
                | EqEq
                | BangEq
                | Not
                | And
                | Or
                | As
                | Eq
                | PlusEq
                | MinusEq
                | StarEq
                | SlashEq
                | PercentEq
                | LAngle
                | RAngle
        )
    }

    pub fn is_delimiter(self) -> bool {
        matches!(
            self,
            LBrace | RBrace | LParen | RParen | LBracket | RBracket | LAngle | RAngle
        )
    }
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Func => "func",
            Var => "var",
            Global => "global",
            If => "if",
            Else => "else",
            Match => "match",
            For => "for",
            While => "while",
            Loop => "loop",
            Break => "break",
            Continue => "continue",
            Return => "return",
            In => "in",
            Import => "import",
            Use => "use",
            Type => "type",
            Ref => "ref",
            To => "to",
            As => "as",
            Alias => "alias",
            Ident(ident) => return ident.with(|str| f.write_str(str)),
            Bool(bool) => return write!(f, "{bool}"),
            Int(int) => return int.with(|str| f.write_str(str)),
            // NOTE: does this escape backslashes? since the input may contain \n, we should not escape backslashes.
            Char(char) => return write!(f, "{char:?}"),
            // NOTE: does this escape backslashes? since the input may contain \n, we should not escape backslashes.
            String(string) => return write!(f, "{string:?}"),
            StringStart(text) => return text.with_original(|str| write!(f, "\"{str}{{")),
            StringMiddle(text) => return text.with_original(|str| write!(f, "}}{str}{{")),
            StringEnd(text) => return text.with_original(|str| write!(f, "}}{str}\"")),
            Comment(comment) => return comment.with(|str| write!(f, "{str}")),
            Plus => "+",
            Minus => "-",
            Star => "*",
            Slash => "/",
            Percent => "%",
            LAngleEq => "<=",
            RAngleEq => ">=",
            EqEq => "==",
            BangEq => "!=",
            Not => "!",
            And => "&&",
            Or => "||",
            Eq => "=",
            PlusEq => "+=",
            MinusEq => "-=",
            StarEq => "*=",
            SlashEq => "/=",
            PercentEq => "%=",
            LBrace => "{",
            RBrace => "}",
            LParen => "(",
            RParen => ")",
            LBracket => "[",
            RBracket => "]",
            LAngle => "<",
            RAngle => ">",
            Dot => ".",
            Comma => ",",
            Arrow => "->",
            Colon => ":",
            ColonColon => "::",
            At => "@",
            Hashtag => "#",
            Dollar => "$",
            Newline => "\n",
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct StringSegment(pub(crate) SymbolId);

impl StringSegment {
    pub fn is_empty(&self) -> bool {
        self.0.with(str::is_empty)
    }

    pub fn with_chars<Ret>(&self, f: impl FnOnce(StringSegmentIter<'_>) -> Ret) -> Ret {
        self.0.with(|str| f(StringSegmentIter(str)))
    }

    pub fn with_original<Ret>(&self, f: impl FnOnce(&str) -> Ret) -> Ret {
        self.0.with(f)
    }
}

impl std::fmt::Debug for StringSegment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with_original(|str| write!(f, "{str:?}",))
    }
}

pub struct StringSegmentIter<'s>(&'s str);

impl Iterator for StringSegmentIter<'_> {
    type Item = char;

    fn next(&mut self) -> Option<Self::Item> {
        let s = &mut self.0;
        let Some(c) = s.chars().next() else {
            return None;
        };
        let bytes = s.as_bytes();
        if c == '\\'
            && let Some(&escaped) = bytes.get(1)
        {
            *s = &s[2..];
            return Some(escaped_byte_to_char(escaped).unwrap());
        }
        *s = &s[c.len_utf8()..];
        Some(c)
    }
}
