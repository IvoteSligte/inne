use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use crate::{Package, Source};

pub mod config;

pub use config::Config;

/// Reads `.inne` files in the same directory as `relative_to`.
/// `relative_to` may also be a directory path itself.
///
/// Returns all the files in the project in the [Context], a list [SourceId]s for modules,
/// the parsed config (if any), and a path to the project root directory.
pub fn read_project(relative_to: &Path) -> std::io::Result<(&Path, Vec<Source>, Option<Config>)> {
    let path = relative_to.as_ref();
    let root_dir_path = directory_containing(path)?;
    let mut modules = Vec::new();
    let mut config = None;

    // TODO: nested folders
    for result in std::fs::read_dir(root_dir_path)? {
        let path = result?.path();
        if crate::is_module_file(&path) {
            let relative_path = path_to_str(path.strip_prefix(root_dir_path).unwrap())?;
            if !crate::is_module_path(crate::strip_extension(relative_path)) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidFilename,
                    format!("invalid .inne module path: '{relative_path}'"),
                ));
            }
            let text = std::fs::read_to_string(&path)?;
            modules.push(Source {
                path: relative_path.to_string(),
                text,
            });
        }
        if crate::is_config_file(&path) {
            let text = std::fs::read_to_string(&path)?;
            config = Some(
                Config::from_str(&text)
                    .map_err(|err| std::io::Error::new(std::io::ErrorKind::Other, err))?,
            );
        }
    }
    Ok((root_dir_path, modules, config))
}

fn path_to_str(path: &Path) -> std::io::Result<&str> {
    path.as_os_str().to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidFilename,
            format!("filename '{}' is not valid unicode", path.display()),
        )
    })
}

/// Tries to find a file named `main.inne` in the current directory and parent directories.
/// If `relative_to` is `Some`, then the directory containing `relative_to` is used as starting point.
/// Returns `Ok(None)` if it cannot be found, otherwise the canonical path to the file.
pub fn find_root(relative_to: Option<&Path>) -> std::io::Result<Option<PathBuf>> {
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

pub fn load_dependencies(config: &Config) -> Vec<Package> {
    if config.dependencies().is_empty() {
        return Vec::new();
    }
    todo!()
}

fn directory_containing(path: &Path) -> std::io::Result<&Path> {
    if path.is_dir() {
        return Ok(path);
    }
    if path.is_file() {
        return Ok(path.parent().unwrap());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("Not a file or directory path: '{}'", path.display()),
    ))
}
