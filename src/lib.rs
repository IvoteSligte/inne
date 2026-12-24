pub mod ffi;
pub mod hir;
pub mod interpreter;
pub mod mir;
pub mod package;
pub mod path;
pub mod project;
pub mod simple;
pub mod typed_hir;

use std::path::{Path, PathBuf};

pub use context::{
    self, Context, ModulePath, Source, SourceId, Sources, SymbolId, Symbols, source, symbol,
};
pub use error::{self, Error, Errors};
pub use hir::{Hir, construct_hir};
pub use interpreter::Interpreter;
pub use mir::{Mir, construct_mir};
pub use package::Package;
pub use parser::{
    self, Ast, LexError, ParseError, Span, Spanned, SpannedToken, StringSegment, Token, ast,
};
pub use path::*;
pub use project::{
    CONFIG_FILE_NAME, CompilationStage, CompilationState, CompilationStateConfig, Config, Project,
    create_project, init_project,
};
pub use typed_hir::{TypedHir, construct_typed_hir};
pub use utils;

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
    source_id: SourceId,
    tokens: impl IntoIterator<Item = SpannedToken>,
) -> (Option<Ast>, Vec<Error>) {
    let (ast, errors) = parser::parse(ctx, source_id, tokens);
    let errors = errors
        .into_iter()
        .map(Error::from_parse_error)
        .collect::<Vec<_>>();
    (errors.is_empty().then_some(ast), errors)
}

/// `root_path` is an optional path to the project root (i.e. `main.inne` file).
/// A root file is searched for relative to the current working directory if `root_path` is `None`.
/// Returns `true` on success.
///
/// Uses a default target directory if `target_dir` is `None`. See [Project::compile] for more info.
/// Due to type system restrictions, the type of `None` must be specified, e.g. `None::<&Path>`.
pub fn compile_and_run(root_path: Option<PathBuf>, target_dir: Option<impl AsRef<Path>>) -> bool {
    use simple::*;

    (|| {
        debug_assert!(root_path.as_ref().is_none_or(|path| path.is_file()));
        let root_path = root_path.or_else(find_project_root)?;
        let project = read_project(&root_path)?;
        let mut ctx = Context::new();
        let package = compile_project(&mut ctx, target_dir, project)?;
        Interpreter::run(&package.mir);
        Some(())
    })()
    .is_some()
}

/// ID of the compiler-internal `%start` function.
pub const START_FUNC_NAME: &str = "%start";

/// ID of the compiler-internal `%main` function.
pub const MAIN_FUNC_NAME: &str = "%main";
