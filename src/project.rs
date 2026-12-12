use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
};

use crate::{Context, Error, Package, Source};

pub mod config;

pub use config::Config;

pub struct Project {
    /// Canonical to the project folder.
    pub path: PathBuf,
    pub modules: Vec<Source>,
    pub config: Config,
}

impl Project {
    /// Reads `.inne` files in the same directory as `relative_to`.
    /// `relative_to` may also be a directory path itself.
    ///
    /// Returns all the files in the project in the [Context], a list [SourceId]s for modules,
    /// the parsed config (if any), and a path to the project root directory.
    pub fn new(relative_to: impl AsRef<Path>) -> io::Result<Project> {
        let folder = directory_containing(relative_to.as_ref())?;
        let config = read_config_in_folder(folder)?;
        let modules = read_modules_in_folder(folder)?;
        Ok(Project {
            path: folder.canonicalize()?,
            modules,
            config,
        })
    }

    #[must_use]
    pub fn compile(self, ctx: &mut Context) -> Result<(Option<Package>, Vec<Error>), CompileError> {
        let (dependencies, errors) = compile_dependencies(ctx, &self.config)?;
        if !errors.is_empty() {
            return Ok((None, errors));
        }
        let mut all_errors = errors;
        macro_rules! r#try {
            // Adds errors to all_errors and returns if the operation fails.
            ($expr:expr) => {{
                let (maybe, errors) = $expr;
                all_errors.extend(errors);
                match maybe {
                    Some(value) => value,
                    None => return Ok((None, all_errors)),
                }
            }};
        }
        let mut asts = Vec::new();
        for source in self.modules {
            let source_id = ctx.sources.add(source);
            let tokens = r#try!(crate::lex(ctx, source_id));
            let ast = r#try!(crate::parse(ctx, tokens));
            asts.push((source_id, ast));
        }
        let ast_refs = asts.iter().map(|(source, ast)| (*source, ast));
        let hir = r#try!(crate::construct_hir(ctx, ast_refs, &dependencies));
        let typed_hir = r#try!(crate::construct_typed_hir(ctx, hir));
        let mir = r#try!(crate::construct_mir(ctx, &typed_hir));
        if !all_errors.is_empty() {
            return Ok((None, all_errors));
        }
        let package = Package::new(ctx, self.config.name, mir, &typed_hir);
        Ok((Some(package), all_errors))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CompileError {
    #[error("The Git at '{git_url}' does not contain an Inne project named '{project_name}'")]
    ProjectNotInGit {
        project_name: String,
        git_url: String,
    },
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub fn read_modules_in_folder(folder: impl AsRef<Path>) -> io::Result<Vec<Source>> {
    let mut modules = Vec::new();

    // TODO: nested folders
    for result in std::fs::read_dir(&folder)? {
        let path = result?.path();
        if crate::is_module_file(&path) {
            let relative_path = path_to_str(path.strip_prefix(&folder).unwrap())?;
            if !crate::is_module_path(crate::strip_extension(relative_path)) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidFilename,
                    format!("invalid .inne module path: '{relative_path}'"),
                ));
            }
            let text = std::fs::read_to_string(&path)?;
            modules.push(Source {
                path: relative_path.to_string(),
                text,
            });
        }
    }
    Ok(modules)
}

pub fn read_config_in_folder(folder: impl AsRef<Path>) -> io::Result<Config> {
    let path = folder.as_ref().join("Project.toml");
    match std::fs::read_to_string(path) {
        Ok(text) => {
            Config::from_str(&text).map_err(|err| io::Error::new(io::ErrorKind::Other, err))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Could not find 'Project.toml' file",
        )),
        Err(err) => Err(io::Error::new(
            err.kind(),
            format!("Failed to read 'Project.toml': {err}"),
        )),
    }
}

fn path_to_str(path: &Path) -> io::Result<&str> {
    path.as_os_str().to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidFilename,
            format!("filename '{}' is not valid unicode", path.display()),
        )
    })
}

/// Tries to find a file named `main.inne` in the current directory and parent directories.
/// If `relative_to` is `Some`, then the directory containing `relative_to` is used as starting point.
/// Returns `Ok(None)` if it cannot be found, otherwise the canonical path to the file.
pub fn find_root(relative_to: Option<&Path>) -> io::Result<Option<PathBuf>> {
    let relative_to = match relative_to {
        Some(path) => directory_containing(&path)?.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let mut dir = relative_to.as_path();
    loop {
        for result in std::fs::read_dir(dir)? {
            if let Ok(entry) = result {
                if &entry.file_name() == OsStr::new("main.inne") && entry.metadata()?.is_file() {
                    return Ok(Some(entry.path().canonicalize()?));
                }
            }
        }
        let Some(parent_dir) = dir.parent() else {
            return Ok(None);
        };
        dir = parent_dir;
    }
}

pub fn compile_dependencies(
    ctx: &mut Context,
    config: &Config,
) -> Result<(Vec<Package>, Vec<Error>), CompileError> {
    let mut packages = Vec::new();
    let mut all_errors = Vec::new();
    for dependency in &config.dependencies {
        let (maybe_package, errors) =
            compile_git_dependency(ctx, &dependency.git_url, &dependency.name)?;
        if let Some(package) = maybe_package {
            packages.push(package);
        }
        all_errors.extend(errors);
    }
    Ok((packages, all_errors))
}

pub fn compile_git_dependency(
    ctx: &mut Context,
    git_url: &str,
    project_name: &str,
) -> Result<(Option<Package>, Vec<Error>), CompileError> {
    match read_git_project(git_url, project_name)? {
        Some(project) => project.compile(ctx),
        None => Err(CompileError::ProjectNotInGit {
            project_name: project_name.to_string(),
            git_url: git_url.to_string(),
        }),
    }
}

pub fn read_git_project(git_url: &str, name: &str) -> io::Result<Option<Project>> {
    let dir = tempfile::TempDir::with_prefix("inne-")?;
    let _repository = git2::Repository::clone(git_url, &dir).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("Failed to clone Git from URL '{git_url}': {err}"),
        )
    })?;
    let mut project = None;
    for_each_project_in_folder(dir, |folder| -> io::Result<()> {
        let config = read_config_in_folder(&folder)?;
        if config.name == name {
            let modules = read_modules_in_folder(&folder)?;
            project = Some(Project {
                path: folder,
                modules,
                config,
            });
        }
        Ok(())
    })?;
    Ok(project)
}

/// Returns a list of canonical paths to folders containing a `Project.toml` file.
#[must_use]
pub fn for_each_project_in_folder(
    folder: impl AsRef<Path>,
    mut f: impl FnMut(PathBuf) -> io::Result<()>,
) -> io::Result<()> {
    fn add_projects_in_folder(
        folder: &Path,
        f: &mut impl FnMut(PathBuf) -> io::Result<()>,
    ) -> io::Result<()> {
        for result in std::fs::read_dir(folder)? {
            let Ok(entry) = result else {
                continue;
            };
            let metadata = entry.metadata()?;
            if &entry.file_name() == OsStr::new("Project.toml") && metadata.is_file() {
                f(entry.path().parent().unwrap().canonicalize()?)?;
                continue;
            }
            if metadata.is_dir() {
                add_projects_in_folder(&entry.path(), f)?;
            }
        }
        Ok(())
    }
    add_projects_in_folder(folder.as_ref(), &mut f)
}

fn directory_containing(path: &Path) -> io::Result<&Path> {
    if path.is_dir() {
        return Ok(path);
    }
    if path.is_file() {
        return Ok(path.parent().unwrap());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("Not a file or directory path: '{}'", path.display()),
    ))
}
