use std::{
    ffi::OsStr,
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    path::{Path, PathBuf},
};

use crate::{Ast, Context, Error, Hir, Mir, ModulePath, Package, Source, SpannedToken, TypedHir};

pub mod compile;
pub mod config;

pub use compile::{CompilationStage, CompilationState, CompilationStateConfig};
pub use config::{CONFIG_FILE_NAME, Config, ConfigParseError, TomlError};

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
        let mut sources = read_sources_in_folder(&config.name, folder)?;
        for source in &mut sources {
            // TODO: Do not read sources from disk that are going to be overridden anyway.
            if let Some(override_index) = overrides
                .iter()
                .position(|r#override| r#override.module_path == source.module_path)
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

    /// Uses a default target directory if `target_dir` is `None`.
    /// It first checks if the environment variable `INNE_TARGET_DIR` is set
    /// and otherwise uses a folder named `target` relative to the project root.
    ///
    /// Due to type system restrictions, the type of `None` must be specified, e.g. `None::<&Path>`.
    #[must_use]
    pub fn compile(
        self,
        ctx: &mut Context,
        target_dir: Option<impl AsRef<Path>>,
        config: CompilationStateConfig,
    ) -> Result<CompilationState, PrecompileError> {
        CompilationState::compile(ctx, target_dir, self, config)
    }

    /// Uses a default target directory if `target_dir` is `None`.
    /// It first checks if the environment variable `INNE_TARGET_DIR` is set
    /// and otherwise uses a folder named `target` relative to the project root.
    ///
    /// Due to type system restrictions, the type of `None` must be specified, e.g. `None::<&Path>`.
    #[must_use]
    pub fn compile_to_package(
        self,
        ctx: &mut Context,
        target_dir: Option<impl AsRef<Path>>,
    ) -> Result<(Option<Package>, Vec<Error>), PrecompileError> {
        let name = self.config.name.clone();
        let config = CompilationStateConfig {
            keep_sources: true,
            ..CompilationStateConfig::typed_hir_and_mir()
        };
        let state = CompilationState::compile(ctx, target_dir, self, config)?;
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

/// Initializes a project in the directory passed in `path`.
#[must_use]
pub fn init_project(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    let Some(name) = path.file_name().filter(|_| path.is_dir()) else {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("'{}' is not a directory", path.display()),
        ));
    };
    let Some(name) = name.to_str() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidFilename,
            format!("Project name '{:?}' is not valid UTF-8", name),
        ));
    };
    check_project_name(name)?;
    let config_path = path.join(CONFIG_FILE_NAME);
    match File::create_new(&config_path) {
        Ok(mut file) => file.write_all(format!("name = \"{name}\"\n").as_bytes())?,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            eprintln!("'{}' already exists. Skipping.", config_path.display());
        }
        Err(err) => return Err(err),
    };
    let main_path = path.join("main.inne");
    match File::create_new(&main_path) {
        Ok(mut file) => file.write_all("print(\"Hello, World!\")\n".as_bytes())?,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            eprintln!("'{}' already exists. Skipping.", config_path.display());
        }
        Err(err) => return Err(err),
    };
    Ok(())
}

/// Creates a new directory with name `name` relative to the current working directory
/// and initializes a project in it.
#[must_use]
pub fn create_project(name: &str) -> io::Result<()> {
    let path = Path::new(name);
    if std::fs::exists(path)? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Directory '{name}' already exists"),
        ));
    }
    check_project_name(name)?;
    std::fs::create_dir(path)?;
    init_project(path)
}

#[must_use]
fn check_project_name(name: &str) -> io::Result<()> {
    utils::is_project_name(name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("'{name}' is not a valid project name"),
        )
    })
}

/// Error that occurs before compilation.
#[derive(Debug, thiserror::Error)]
pub enum PrecompileError {
    #[error("The Git at '{git_url}' does not contain an Inne project named '{project_name}'")]
    ProjectNotInGit {
        project_name: String,
        git_url: String,
    },
    #[error("The path to the project '{path}' must be valid UTF-8")]
    ProjectPathIsNotUtf8 { path: PathBuf },

    #[error(transparent)]
    Io(#[from] io::Error),
}

#[must_use]
pub fn for_each_source_in_folder(
    project_name: &str,
    folder: impl AsRef<Path>,
    mut f: impl FnMut(Source) -> io::Result<()>,
) -> io::Result<()> {
    // TODO: nested folders
    for result in std::fs::read_dir(&folder)? {
        let full_path = result?.path();
        if crate::is_module_file(&full_path) {
            let relative_path =
                crate::strip_extension(path_to_str(full_path.strip_prefix(&folder).unwrap())?);
            if !crate::is_module_path(relative_path) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidFilename,
                    format!("invalid .inne module path: '{relative_path}'"),
                ));
            }
            let text = std::fs::read_to_string(&full_path)?;
            let module_path = ModulePath::new(&project_name, relative_path);
            f(Source {
                full_path,
                module_path,
                text,
            })?;
        }
    }
    Ok(())
}

pub fn read_sources_in_folder(
    project_name: &str,
    folder: impl AsRef<Path>,
) -> io::Result<Vec<Source>> {
    let mut sources = Vec::new();
    for_each_source_in_folder(project_name, folder, |source| {
        sources.push(source);
        Ok(())
    })?;
    Ok(sources)
}

pub fn read_config_in_folder(folder: impl AsRef<Path>) -> io::Result<Config> {
    let path = folder.as_ref().join(CONFIG_FILE_NAME);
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
    target_dir: impl AsRef<Path>,
    config: &Config,
) -> Result<(Vec<Package>, Vec<Error>), PrecompileError> {
    let mut packages = Vec::new();
    let mut all_errors = Vec::new();
    if !config.dependencies.is_empty() {
        for dependency in &config.dependencies {
            let (maybe_package, errors) =
                compile_git_dependency(ctx, &target_dir, &dependency.git_url, &dependency.name)?;
            if let Some(package) = maybe_package {
                packages.push(package);
            }
            all_errors.extend(errors);
        }
    }
    Ok((packages, all_errors))
}

pub fn compile_git_dependency(
    ctx: &mut Context,
    target_dir: impl AsRef<Path>,
    git_url: &str,
    project_name: &str,
) -> Result<(Option<Package>, Vec<Error>), PrecompileError> {
    eprintln!("Compiling dependency '{project_name}'");
    let output_dir_name = {
        let mut hasher = DefaultHasher::new();
        git_url.hash(&mut hasher);
        encode_base64(hasher.finish())
    };
    let output_dir = target_dir.as_ref().join(output_dir_name);
    let Some(project) = read_git_project(output_dir, git_url, project_name)? else {
        return Err(PrecompileError::ProjectNotInGit {
            project_name: project_name.to_string(),
            git_url: git_url.to_string(),
        });
    };
    project.compile_to_package(ctx, Some(target_dir))
}

pub fn read_git_project(
    output_dir: impl AsRef<Path>,
    git_url: &str,
    name: &str,
) -> io::Result<Option<Project>> {
    match git2::Repository::clone(git_url, &output_dir) {
        Ok(_repository) => {}
        // The Git may have already been cloned by a different dependency, which is fine.
        // This assumes that the repository is on the right commit and in a valid state,
        // which may need to change in the future.
        Err(err) if err.code() == git2::ErrorCode::Exists => {
            // TODO: pull so that the repo is up-to-date
        }
        Err(err) => {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("Failed to clone Git from URL '{git_url}': {err}"),
            ));
        }
    };
    let mut project = None;
    for_each_project_in_folder(output_dir, |folder| -> io::Result<()> {
        let config = read_config_in_folder(&folder)?;
        if config.name == name {
            let sources = read_sources_in_folder(&config.name, &folder)?;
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

fn encode_base64(mut n: u64) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz01234567890_-";

    let mut encoded = String::with_capacity(11);
    for _ in 0..11 {
        encoded.push(TABLE[(n % 64) as usize] as _);
        n /= 64;
    }
    encoded
}
