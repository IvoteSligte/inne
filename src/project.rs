use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
};

use crate::{Ast, Context, Error, Hir, Mir, Package, Source, SpannedToken, TypedHir};

pub mod config;

pub use config::Config;

// TODO: error when two dependencies use the same name

pub struct Project {
    /// Canonical path to the project folder.
    pub path: PathBuf,
    pub sources: Vec<Source>,
    pub config: Config,
}

impl Project {
    /// Constructs a project from the path to its folder.
    pub fn new(relative_to: impl AsRef<Path>) -> io::Result<Project> {
        Self::new_with_sources(relative_to, [])
    }

    /// Constructs a project from the path to its folder.
    /// Whenever a missing file is encountered, `sources` is checked first, and the file system second.
    pub fn new_with_sources(
        relative_to: impl AsRef<Path>,
        sources: impl IntoIterator<Item = Source>,
    ) -> io::Result<Project> {
        let mut overrides = Vec::from_iter(sources);
        let folder = directory_containing(relative_to.as_ref())?;
        let config = read_config_in_folder(folder)?;
        let mut sources = read_sources_in_folder(folder)?;
        for source in &mut sources {
            // TODO: Do not read sources from disk that are going to be overridden anyway.
            if let Some(override_index) = overrides
                .iter()
                .position(|r#override| r#override.path == source.path)
            {
                let r#override = overrides.swap_remove(override_index);
                source.text = r#override.text;
            }
        }
        Ok(Project {
            path: folder.canonicalize()?,
            sources,
            config,
        })
    }

    #[must_use]
    pub fn compile_to_state(
        self,
        ctx: &mut Context,
        config: CompilationStateConfig,
    ) -> Result<CompilationState, PrecompileError> {
        CompilationState::compile(ctx, self, config)
    }

    #[must_use]
    pub fn compile(
        self,
        ctx: &mut Context,
    ) -> Result<(Option<Package>, Vec<Error>), PrecompileError> {
        let name = self.config.name.clone();
        let state =
            CompilationState::compile(ctx, self, CompilationStateConfig::typed_hir_and_mir())?;
        let Some((typed_hir, mir)) = state.typed_hir.zip(state.mir) else {
            return Ok((None, state.errors));
        };
        if !state.errors.is_empty() {
            return Ok((None, state.errors));
        }
        let package = Package::new(ctx, name, mir, &typed_hir);
        Ok((Some(package), state.errors))
    }
}

#[derive(Default)]
pub struct CompilationState {
    pub sources: Option<Vec<Source>>,
    pub tokens: Option<Vec<Vec<SpannedToken>>>,
    pub asts: Option<Vec<Ast>>,
    pub hir: Option<Hir>,
    pub typed_hir: Option<TypedHir>,
    pub mir: Option<Mir>,
    pub errors: Vec<Error>,
}

impl CompilationState {
    pub fn compile(
        ctx: &mut Context,
        project: Project,
        config: CompilationStateConfig,
    ) -> Result<Self, PrecompileError> {
        let mut _self = Self::default();
        let (dependencies, errors) = compile_dependencies(ctx, &project.config)?;
        _self.errors = errors;
        if !_self.errors.is_empty() {
            return Ok(_self);
        }
        macro_rules! return_if_stage {
            ($stage:ident) => {
                if config.final_stage == CompilationStage::$stage {
                    return Ok(_self);
                }
            };
        }
        macro_rules! r#try {
            // Adds errors to all_errors and returns if the operation fails.
            ($expr:expr) => {{
                let (maybe, errors) = $expr;
                _self.errors.extend(errors);
                match maybe {
                    Some(value) => value,
                    None => return Ok(_self),
                }
            }};
        }
        if config.keep_sources {
            _self.sources = Some(project.sources.clone());
        }
        return_if_stage!(Sources);
        let mut asts = Vec::new();
        for source in project.sources {
            let source_id = ctx.sources.add(source);
            let tokens = r#try!(crate::lex(ctx, source_id));
            if config.keep_tokens {
                // TODO: remove this unnecessary clone
                _self.tokens.get_or_insert_default().push(tokens.clone());
            }
            if config.final_stage == CompilationStage::Tokens {
                continue;
            }
            let ast = r#try!(crate::parse(ctx, tokens));
            if config.keep_asts {
                // TODO: remove this unnecessary clone
                _self.asts.get_or_insert_default().push(ast.clone());
            }
            asts.push((source_id, ast));
        }
        return_if_stage!(Tokens);
        return_if_stage!(Ast);
        let ast_refs = asts.iter().map(|(source, ast)| (*source, ast));
        let hir = r#try!(crate::construct_hir(ctx, ast_refs, &dependencies));
        if config.keep_hir {
            // TODO: remove this unnecessary clone (if final_stage < TypedHir)
            _self.hir = Some(hir.clone());
        }
        return_if_stage!(Hir);
        let typed_hir = r#try!(crate::construct_typed_hir(ctx, hir));
        if config.keep_typed_hir {
            // TODO: remove this unnecessary clone
            _self.typed_hir = Some(typed_hir.clone());
        }
        return_if_stage!(TypedHir);
        let mir = r#try!(crate::construct_mir(ctx, &typed_hir));
        if config.keep_mir {
            _self.mir = Some(mir);
        }
        return_if_stage!(Mir);
        Ok(_self)
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub struct CompilationStateConfig {
    pub keep_sources: bool,
    pub keep_tokens: bool,
    pub keep_asts: bool,
    pub keep_hir: bool,
    pub keep_typed_hir: bool,
    pub keep_mir: bool,
    pub final_stage: CompilationStage,
}

impl CompilationStateConfig {
    pub fn only_stage(stage: CompilationStage) -> Self {
        let mut _self = Self {
            final_stage: stage,
            ..Default::default()
        };
        match stage {
            CompilationStage::Sources => _self.keep_sources = true,
            CompilationStage::Tokens => _self.keep_tokens = true,
            CompilationStage::Ast => _self.keep_asts = true,
            CompilationStage::Hir => _self.keep_hir = true,
            CompilationStage::TypedHir => _self.keep_typed_hir = true,
            CompilationStage::Mir => _self.keep_mir = true,
        }
        _self
    }

    pub fn only_hir() -> Self {
        Self {
            keep_hir: true,
            final_stage: CompilationStage::Hir,
            ..Default::default()
        }
    }

    pub fn only_mir() -> Self {
        Self {
            keep_mir: true,
            final_stage: CompilationStage::Mir,
            ..Default::default()
        }
    }

    pub fn typed_hir_and_mir() -> Self {
        Self {
            keep_typed_hir: true,
            keep_mir: true,
            final_stage: CompilationStage::Mir,
            ..Default::default()
        }
    }

    /// Does all the stages that may produce errors,
    /// but does not keep anything (except errors).
    pub fn check() -> Self {
        Self {
            final_stage: CompilationStage::TypedHir,
            ..Default::default()
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, clap::ValueEnum)]
pub enum CompilationStage {
    /// Read sources from disk without any compilation.
    #[default]
    Sources,
    Tokens,
    Ast,
    Hir,
    TypedHir,
    Mir,
}

#[derive(Debug, thiserror::Error)]
pub enum PrecompileError {
    #[error("The Git at '{git_url}' does not contain an Inne project named '{project_name}'")]
    ProjectNotInGit {
        project_name: String,
        git_url: String,
    },
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[must_use]
pub fn for_each_source_in_folder(
    folder: impl AsRef<Path>,
    mut f: impl FnMut(Source) -> io::Result<()>,
) -> io::Result<()> {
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
            f(Source {
                path: relative_path.to_string(),
                text,
            })?;
        }
    }
    Ok(())
}

pub fn read_sources_in_folder(folder: impl AsRef<Path>) -> io::Result<Vec<Source>> {
    let mut sources = Vec::new();
    for_each_source_in_folder(folder, |source| {
        sources.push(source);
        Ok(())
    })?;
    Ok(sources)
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
) -> Result<(Vec<Package>, Vec<Error>), PrecompileError> {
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
) -> Result<(Option<Package>, Vec<Error>), PrecompileError> {
    match read_git_project(git_url, project_name)? {
        Some(project) => project.compile(ctx),
        None => Err(PrecompileError::ProjectNotInGit {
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
            let sources = read_sources_in_folder(&folder)?;
            project = Some(Project {
                path: folder,
                sources,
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
            if entry.file_name() == OsStr::new(".git") {
                // Prevent recursing into the .git folder, which does not break anything,
                // but it is unnecessary.
                continue;
            }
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
