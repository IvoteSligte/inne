//! Every function in this module returns `None` on failure.
//! Errors are logged directly to stderr.

use std::path::{Path, PathBuf};

use crate::{
    Ast, Config, Context, Error, Hir, Mir, Package, Source, SourceId, SpannedToken, TypedHir,
    project,
};

pub fn find_project_root() -> Option<PathBuf> {
    match project::find_root(None) {
        Ok(Some(path)) => Some(path),
        Ok(None) => {
            eprintln!(
                "Could not find file 'main.inne' in the current directory or in a parent directory."
            );
            None
        }
        Err(err) => {
            eprintln!("Internal error while searching for 'main.inne': {}", err);
            None
        }
    }
}

pub fn read_project(root_path: &Path) -> Option<(&Path, Vec<Source>, Option<Config>)> {
    match project::read_project(&root_path) {
        Ok(out) => Some(out),
        Err(err) => {
            eprintln!("Internal error while reading modules: {}", err);
            return None;
        }
    }
}

pub fn construct_tokens(ctx: &mut Context, source: SourceId) -> Option<Vec<SpannedToken>> {
    let (maybe_tokens, errors) = crate::lex(ctx, source);
    eprint_errors(ctx, &errors);
    maybe_tokens
}

pub fn construct_ast(ctx: &Context, tokens: impl IntoIterator<Item = SpannedToken>) -> Option<Ast> {
    let (maybe_ast, errors) = crate::parse(ctx, tokens);
    eprint_errors(ctx, &errors);
    maybe_ast
}

pub fn construct_hir<'ir>(
    ctx: &Context,
    asts: impl IntoIterator<Item = (SourceId, &'ir Ast)>,
    dependencies: &[Package],
) -> Option<Hir> {
    match crate::construct_hir(ctx, asts, dependencies) {
        Ok(hir) => Some(hir),
        Err(errors) => {
            eprint_errors(ctx, &errors);
            None
        }
    }
}

pub fn construct_typed_hir(ctx: &Context, hir: Hir) -> Option<TypedHir> {
    match crate::construct_typed_hir(ctx, hir) {
        Ok(typed_hir) => Some(typed_hir),
        Err(errors) => {
            eprint_errors(ctx, &errors);
            None
        }
    }
}

pub fn construct_mir<'typed_hir, 'src: 'typed_hir>(
    ctx: &Context,
    typed_hir: &'typed_hir TypedHir,
) -> Option<Mir> {
    match crate::construct_mir(ctx, typed_hir) {
        Ok(mir) => Some(mir),
        Err(errors) => {
            eprint_errors(ctx, &errors);
            None
        }
    }
}

pub fn eprint_errors(ctx: &Context, errors: &[Error]) {
    ctx.with(|| {
        for error in errors {
            error.eprint();
        }
    })
}
