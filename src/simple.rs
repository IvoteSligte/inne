//! Every function in this module returns `None` on failure.
//! Errors are logged directly to stderr.

use std::path::{Path, PathBuf};

use crate::{Context, Error, Package, Project, project};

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
