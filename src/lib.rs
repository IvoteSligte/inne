pub mod hir;
pub mod interpreter;
pub mod mir;
pub mod package;
pub mod path;
pub mod project;
pub mod simple;
pub mod typed_hir;
mod util;
pub mod value;

use std::path::PathBuf;

pub use error::Errors;
pub use error::*;
pub use hir::{Hir, construct_hir};
pub use interpreter::Interpreter;
pub use mir::{Mir, construct_mir};
pub use package::Package;
pub use parser::{
    self, Ast, Context, LexError, ParseError, Source, SourceId, Sources, Span, Spanned,
    SpannedToken, StringSegment, SymbolId, Symbols, Token, ast,
};
pub use path::*;
pub use project::*;
pub use typed_hir::{TypedHir, construct_typed_hir};
pub use value::Value;

pub fn lex(ctx: &mut Context, source: SourceId) -> (Option<Vec<(Token, Span)>>, Vec<Error>) {
    let (tokens, errors) = parser::lex(ctx, source);
    let errors = errors
        .into_iter()
        .map(Error::from_lex_error)
        .collect::<Vec<_>>();
    (errors.is_empty().then_some(tokens), errors)
}

pub fn parse(
    ctx: &Context,
    tokens: impl IntoIterator<Item = SpannedToken>,
) -> (Option<Ast>, Vec<Error>) {
    let (ast, errors) = parser::parse(ctx, tokens);
    let errors = errors
        .into_iter()
        .map(Error::from_parse_error)
        .collect::<Vec<_>>();
    (errors.is_empty().then_some(ast), errors)
}

/// `root_path` is an optional path to the project root (i.e. `main.inne` file).
/// A root file is searched for relative to the current working directory if `root_path` is `None`.
/// Returns `true` on success.
pub fn compile_and_run(root_path: Option<PathBuf>) -> bool {
    use simple::*;

    (|| {
        debug_assert!(root_path.as_ref().is_none_or(|path| path.is_file()));
        let root_path = root_path.or_else(find_project_root)?;
        let (_, modules, config) = read_project(&root_path)?;
        let dependencies = config.as_ref().map(load_dependencies).unwrap_or(Vec::new());
        let mut ctx = Context::new();
        let mut asts = Vec::new();
        for source in modules {
            let source_id = ctx.sources.add(source);
            let tokens = construct_tokens(&mut ctx, source_id)?;
            let ast = construct_ast(&ctx, tokens)?;
            asts.push((source_id, ast));
        }
        let ast_refs = asts.iter().map(|(source, ast)| (*source, ast));
        let hir = construct_hir(&ctx, ast_refs, &dependencies)?;
        let typed_hir = construct_typed_hir(&ctx, hir)?;
        let mir = construct_mir(&ctx, &typed_hir)?;
        Interpreter::run(&mir);
        Some(())
    })()
    .is_some()
}
