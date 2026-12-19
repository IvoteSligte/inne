use std::{ffi::OsStr, path::Path};

use crate::CONFIG_FILE_NAME;

/// Checks if the given path is a file path to an Inne module.
/// Does not check if the path is valid for use as a 'module path'. Use [is_module_path] for that.
///
/// Note that time-of-check-time-of-use errors may still occur after this check.
pub fn is_module_file(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    path.is_file() && path.extension() == Some(OsStr::new("inne"))
}

/// Checks if the given path is a file path to an Inne project config file.
///
/// Note that time-of-check-time-of-use errors may still occur after this check.
pub fn is_config_file(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    path.is_file() && path.file_name() == Some(OsStr::new(CONFIG_FILE_NAME))
}

/// Checks that the path is a valid 'module path'.
/// Module paths must be relative to the project root and consist of valid
/// Inne identifiers separated by platform-specific separators.
/// They may not have a file extension. Use [strip_extension] to remove it.
pub fn is_module_path(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    path.is_relative()
        && path
            .iter()
            .all(|os_str| os_str.to_str().is_some_and(is_identifier))
}

pub fn is_root_module_path(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    is_module_path(path) && path == Path::new("main")
}
pub fn module_path_segments(path: &str) -> impl Iterator<Item = &str> + Clone {
    Path::new(path)
        .iter()
        .map(|segment| segment.to_str().unwrap())
}

pub fn module_path_parent(path: &str) -> Option<&str> {
    Path::new(path)
        .parent()
        .map(|parent| parent.to_str().unwrap())
}

pub fn strip_extension(path: &str) -> &str {
    let Some(ext_dot) = path.rfind('.') else {
        return path;
    };
    // If the dot is not part of the file extension, such as in `.config/file`, skip.
    if let Some(dir_slash) = path.rfind(std::path::MAIN_SEPARATOR)
        && dir_slash > ext_dot
    {
        return path;
    }
    &path[..ext_dot]
}

pub fn is_identifier(str: &str) -> bool {
    let mut chars = str.chars();
    chars.next().is_some_and(char::is_alphabetic) && chars.all(|c| c.is_alphanumeric() || c == '_')
}
