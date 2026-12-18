use std::ops::Range;

use toml_edit::{Document, Item, Table, TableLike, Value};

pub use toml_edit::TomlError;

#[derive(Debug)]
pub enum ConfigParseError {
    TomlError(TomlError),
    MissingItem(String),
    ExpectedString { key: String, span: Range<usize> },
    ExpectedTable { key: String, span: Range<usize> },
    InvalidPackageName { name: String, span: Range<usize> },
    InvalidGitUrl { url: String, span: Range<usize> },
    MissingPackageName,
}

impl std::fmt::Display for ConfigParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ConfigParseError::*;
        match self {
            TomlError(toml_error) => toml_error.fmt(f),
            MissingItem(name) => write!(f, "Expected item '{name}'"),
            ExpectedString { key, span: _ } => write!(f, "Expected string value for key '{key}'"),
            ExpectedTable { key, span: _ } => {
                write!(f, "Expected 'key = value' items under '{key}'")
            }
            InvalidPackageName { name, span: _ } => {
                write!(
                    f,
                    "Invalid package name '{name}'. Package names may only contain alphabetic characters and underscores"
                )
            }
            InvalidGitUrl { url, span: _ } => {
                write!(
                    f,
                    "Invalid Git URL '{url}'. Git URLs should start with 'https://' and end in '.git'"
                )
            }
            MissingPackageName => {
                write!(f, "Missing 'name = \"package name\"' item")
            }
        }
    }
}

impl std::error::Error for ConfigParseError {}

type Result<T> = std::result::Result<T, ConfigParseError>;
type Error = ConfigParseError;

pub struct Config {
    /// Package name.
    pub name: String,
    pub dependencies: Vec<Dependency>,
}

impl Config {
    /// Parses `source` into a valid config.
    /// Ignores unused items.
    /// Does not check whether referenced git repositories exist.
    #[must_use]
    pub fn from_str(src: &str) -> Result<Self> {
        let document = Document::parse(src).map_err(Error::TomlError)?;
        Ok(Self {
            name: get_package_name(document.as_table())?,
            dependencies: get_dependencies(src, document.as_table())?,
        })
    }
}

pub struct Dependency {
    pub name: String,
    /// The URL for the git repository containing the package.
    pub git_url: String,
}

fn get_item<'doc, 'src>(
    table: &'doc impl TableLike,
    key: &str,
) -> Result<(&'doc Item, Range<usize>)> {
    let (key, item) = table
        .get_key_value(key)
        .ok_or_else(|| Error::MissingItem(key.to_string()))?;
    Ok((item, item.span().unwrap_or_else(|| key.span().unwrap())))
}

fn get_string<'doc>(document: &'doc impl TableLike, key: &str) -> Result<(String, Range<usize>)> {
    let (item, span) = get_item(document, key)?;
    let Item::Value(Value::String(name)) = item else {
        return Err(Error::ExpectedString {
            key: key.to_string(),
            span,
        });
    };
    let span = name.span().unwrap();
    Ok((name.value().clone(), span))
}

fn try_get_item<'doc, 'src>(
    table: &'doc impl TableLike,
    key: &str,
) -> Option<(&'doc Item, Range<usize>)> {
    table
        .get_key_value(key)
        .map(|(key, item)| (item, item.span().unwrap_or_else(|| key.span().unwrap())))
}

fn try_get_table<'doc, 'src>(
    table: &'doc impl TableLike,
    key: &str,
) -> Result<Option<&'doc Table>> {
    let Some((item, span)) = try_get_item(table, key) else {
        return Ok(None);
    };
    let Item::Table(table) = item else {
        return Err(Error::ExpectedTable {
            key: key.to_string(),
            span,
        });
    };
    Ok(Some(table))
}

#[must_use]
fn check_package_name((name, span): (&str, Range<usize>)) -> Result<()> {
    if name
        .as_bytes()
        .iter()
        .any(|&b| !b.is_ascii_alphabetic() && b != b'_')
    {
        return Err(Error::InvalidPackageName {
            name: name.to_string(),
            span,
        });
    };
    Ok(())
}

fn get_package_name<'doc>(table: &'doc impl TableLike) -> Result<String> {
    let (name, span) = get_string(table, "name")?;
    check_package_name((&name, span))?;
    Ok(name)
}

fn get_dependencies<'doc>(src: &str, table: &'doc impl TableLike) -> Result<Vec<Dependency>> {
    let Some(table) = try_get_table(table, "dependencies")? else {
        return Ok(Vec::new());
    };
    table
        .get_values()
        .into_iter()
        .map(|(keys, value)| {
            if keys.is_empty() {
                return Err(Error::MissingPackageName);
            }
            if keys.len() > 1 {
                let start = keys[0].span().unwrap_or(0..0).start;
                let end = keys.last().unwrap().span().unwrap_or(0..0).end;
                return Err(Error::InvalidPackageName {
                    name: src[start..end].to_string(),
                    span: start..end,
                });
            }
            let name_span = keys[0].span().unwrap_or(0..0);
            let name = keys[0].to_string();
            check_package_name((&name, name_span.clone()))?;

            let Value::String(git_url) = value else {
                let span = value.span().unwrap_or(name_span);
                return Err(Error::ExpectedString { key: name, span });
            };
            let span = git_url.span().unwrap_or(name_span);
            let git_url = git_url.value().clone();
            if !git_url.starts_with("https://") || !git_url.ends_with(".git") {
                return Err(Error::InvalidGitUrl { url: git_url, span });
            }
            Ok(Dependency { name, git_url })
        })
        .collect()
}
