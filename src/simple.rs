//! Every function in this module returns `None` on failure.
//! Errors are logged directly to stderr.

use std::path::{Path, PathBuf};

use crate::{
    Ast, Context, Error, Hir, Mir, Package, Project, SourceId, SpannedToken, TypedHir, project,
};

// TODO: get rid of this module and just provide convenience functions for error handling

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

pub fn read_project(root_path: &Path) -> Option<Project> {
    match Project::new(&root_path) {
        Ok(out) => Some(out),
        Err(err) => {
            eprintln!("Failed to load project: {}", err);
            return None;
        }
    }
}

macro_rules! eprint_on_error {
    ($ctx:expr, $expr:expr) => {{
        let (maybe, errors) = $expr;
        eprint_errors($ctx, &errors);
        maybe
    }};
}

pub fn construct_tokens(ctx: &mut Context, source_id: SourceId) -> Option<Vec<SpannedToken>> {
    eprint_on_error!(ctx, crate::lex(ctx, source_id))
}

pub fn construct_ast(
    ctx: &Context,
    source_id: SourceId,
    tokens: impl IntoIterator<Item = SpannedToken>,
) -> Option<Ast> {
    eprint_on_error!(ctx, crate::parse(ctx, source_id, tokens))
}

pub fn construct_hir<'ir>(
    ctx: &mut Context,
    asts: impl IntoIterator<Item = (SourceId, &'ir Ast)>,
    dependencies: &[Package],
) -> Option<Hir> {
    eprint_on_error!(ctx, crate::construct_hir(ctx, asts, dependencies))
}

pub fn construct_typed_hir(ctx: &Context, hir: Hir) -> Option<TypedHir> {
    eprint_on_error!(ctx, crate::construct_typed_hir(ctx, hir))
}

pub fn construct_mir<'typed_hir, 'src: 'typed_hir>(
    ctx: &Context,
    typed_hir: &'typed_hir TypedHir,
) -> Option<Mir> {
    eprint_on_error!(ctx, crate::construct_mir(ctx, typed_hir))
}

pub fn compile_project(
    ctx: &mut Context,
    target_dir: Option<impl AsRef<Path>>,
    project: Project,
) -> Option<Package> {
    eprint_on_error!(
        ctx,
        match project.compile_to_package(ctx, target_dir) {
            Ok(ok) => ok,
            Err(compile_error) => {
                eprintln!("Failed to compile project: {compile_error}");
                return None;
            }
        }
    )
}

pub fn eprint_errors(ctx: &Context, errors: &[Error]) {
    for error in errors {
        error.eprint(ctx);
    }
}
