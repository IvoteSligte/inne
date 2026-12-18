use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Instant;

use inne::{Context, Error, Source};
use tower_lsp_server::ls_types::*;

pub struct Project {
    pub path: PathBuf,
    pub files: Vec<File>,
}

impl Project {
    /// Returns `None` on error.
    pub fn new(path: PathBuf) -> Option<Self> {
        Some(Self {
            path,
            files: Vec::new(),
        })
    }

    // FIXME: accessing by URI is ambiguous if relative URIs are allowed, so maybe prefer absolute paths?
    /// Returns the index of the file in the project and a reference to the file itself.
    pub fn get_file(&self, uri: &Uri) -> Option<(usize, &File)> {
        self.files
            .iter()
            .enumerate()
            .find(|(_, file)| &file.uri == uri)
    }

    pub fn get_file_mut(&mut self, uri: &Uri) -> Option<&mut File> {
        self.files.iter_mut().find(|file| &file.uri == uri)
    }

    pub fn analyze(&self) -> (Context, Vec<Error>) {
        let (ctx, maybe_state) = self.compile_to_state(inne::CompilationStateConfig::check());
        let errors = match maybe_state {
            Some(state) => {
                eprintln!("Analyzing project yielded {} errors", state.errors.len());
                state.errors
            }
            None => {
                eprintln!("Failed to analyze project. Fatal pre-compilation errors encountered");
                Vec::new()
            }
        };
        (ctx, errors)
    }

    pub fn compile_to_state(
        &self,
        config: inne::CompilationStateConfig,
    ) -> (Context, Option<inne::CompilationState>) {
        let sources = self.files.iter().map(|file| inne::Source {
            path: file.path.clone(),
            text: file.text.clone(),
        });
        let mut ctx = Context::new();
        macro_rules! r#try {
            ($expr:expr) => {
                match $expr {
                    Ok(ok) => ok,
                    Err(err) => {
                        eprintln!("Compilation error: {err}");
                        return (ctx, None);
                    }
                }
            };
        }
        let project = r#try!(inne::Project::new_with_sources(&self.path, sources));
        let state = r#try!(project.compile_to_state(&mut ctx, config));
        (ctx, Some(state))
    }
}

/// Finds the root of a project, given the path to a file in it.
pub fn find_root(path_to_file: &Path) -> Option<PathBuf> {
    match inne::project::find_root(Some(path_to_file)) {
        // NOTE: unwrap can theoretically fail if the file was removed since the last check
        Ok(Some(path)) => Some(path.canonicalize().unwrap()),
        Ok(None) => {
            // TODO: show this message to the user
            eprintln!("Cannot find project root ('main.inne')");
            None
        }
        Err(err) => {
            eprintln!(
                "Error while searching for project root ('main.inne'): {}",
                err
            );
            None
        }
    }
}

pub struct File {
    pub version: Option<i32>,
    pub uri: Uri,
    /// Source-code and filename of the file contained.
    pub source: Source,
    /// The last-computed list of semantic tokens and its `result_id`.
    pub semantic_tokens: HashMap<String, (Instant, Vec<SemanticToken>)>,
}

impl File {
    pub fn new(uri: &Uri, source: Source, version: Option<i32>) -> Self {
        Self {
            version,
            uri: uri.clone(),
            source,
            semantic_tokens: HashMap::new(),
        }
    }
}

impl Deref for File {
    type Target = Source;

    fn deref(&self) -> &Self::Target {
        &self.source
    }
}

pub fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
    uri.to_file_path().as_deref().map(Path::to_path_buf)
}

pub fn get_file<'p>(projects: &'p [Project], uri: &Uri) -> Option<(usize, &'p File)> {
    projects.iter().find_map(|project| project.get_file(uri))
}
