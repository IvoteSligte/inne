pub mod ast;
pub mod context;
pub mod diagnosis;
pub mod lexer;
pub mod parser;
pub mod token;
mod util;

pub use ast::*;
pub use context::*;
pub use lexer::*;
pub use parser::*;
pub use token::*;

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub source_id: SourceId,
}

impl Span {
    pub fn new(start: usize, end: usize, source_id: SourceId) -> Self {
        Self {
            start,
            end,
            source_id,
        }
    }

    pub fn union(self, other: Self) -> Self {
        debug_assert_eq!(self.source_id, other.source_id);
        Self {
            start: self.start,
            end: other.end,
            source_id: self.source_id,
        }
    }

    pub fn contains(&self, offset: usize) -> bool {
        self.start <= offset && self.end > offset
    }

    pub fn range(&self) -> std::ops::Range<usize> {
        std::ops::Range {
            start: self.start,
            end: self.end,
        }
    }
}

impl std::fmt::Debug for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        <Self as std::fmt::Display>::fmt(self, f)
    }
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.start.fmt(f)?;
        f.write_str("..")?;
        self.end.fmt(f)
    }
}

pub type Spanned<T> = (T, Span);
