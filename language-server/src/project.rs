use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Instant;

use inne::{Context, Error, Hir, Package, Source};
use tower_lsp_server::ls_types::*;

pub struct Project {
    pub files: Vec<File>,
    pub dependencies: Vec<Package>,
}

impl Project {
    /// Returns `None` on error.
    pub fn new(root_path: &Path) -> Option<Self> {
        let project = match inne::read_project(&root_path) {
            Ok(out) => out,
            Err(err) => {
                eprintln!("Failed to read project modules: {}", err);
                return None;
            }
        };
        let dependencies = project
            .config
            .as_ref()
            .map(inne::load_dependencies)
            .unwrap_or(Vec::new());
        Some(Self {
            files: project
                .modules
                .into_iter()
                .map(|source| {
                    // NOTE: unwrap can theoretically fail if the file was removed since the last check
                    let path = project.path.join(&source.path);
                    let uri = Uri::from_file_path(path)
                        .unwrap_or_else(|| panic!("The file at '{}' does not exist", source.path));
                    File::new(&uri, source, None)
                })
                .collect::<Vec<_>>(),
            dependencies,
        })
    }

    // FIXME: accessing by URI is ambiguous if relative URIs are allowed, so maybe prefer absolute paths?
    pub fn get_file(&self, uri: &Uri) -> Option<&File> {
        self.files.iter().find(|file| &file.uri == uri)
    }

    pub fn get_file_mut(&mut self, uri: &Uri) -> Option<&mut File> {
        self.files.iter_mut().find(|file| &file.uri == uri)
    }

    pub fn analyze(&self) -> (Context, Vec<Error>) {
        let mut all_errors = Vec::new();
        let (ctx, maybe_hir, errors) = self.compile_to_hir();
        all_errors.extend(errors);
        let Some(hir) = maybe_hir else {
            return (ctx, all_errors);
        };
        eprintln!("Converting HIR to Typed HIR");
        let _typed_hir = match inne::construct_typed_hir(&ctx, hir) {
            Ok(typed_hir) => typed_hir,
            Err(errors) => {
                all_errors.extend(errors);
                return (ctx, all_errors);
            }
        };
        eprintln!("Analyzing project yielded {} errors", all_errors.len());
        // NOTE: THIR -> MIR currently does not produce diagnostics, so it is skipped
        (ctx, all_errors)
    }

    pub fn compile_to_hir(&self) -> (Context, Option<Hir>, Vec<Error>) {
        let mut ctx = Context::new();
        let mut all_errors = Vec::new();
        let mut asts = Vec::new();
        for file in &self.files {
            eprintln!("Lexing file '{}'", file.path);
            let source_id = ctx.sources.add(file.source.clone());
            let (maybe_tokens, errors) = inne::lex(&mut ctx, source_id);
            all_errors.extend(errors);
            let Some(tokens) = maybe_tokens else {
                continue;
            };
            eprintln!("Parsing file '{}'", file.path);
            let (maybe_ast, errors) = inne::parse(&ctx, tokens);
            all_errors.extend(errors);
            let Some(ast) = maybe_ast else {
                continue;
            };
            asts.push((source_id, ast));
        }
        if !all_errors.is_empty() {
            return (ctx, None, all_errors);
        }
        eprintln!("Converting ASTs to HIR");
        let asts = asts.iter().map(|(source_id, ast)| (*source_id, ast));
        let hir = match inne::construct_hir(&ctx, asts, &self.dependencies) {
            Ok(hir) => hir,
            Err(errors) => {
                all_errors.extend(errors);
                return (ctx, None, all_errors);
            }
        };
        (ctx, Some(hir), all_errors)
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

pub fn get_file<'p>(projects: &'p [Project], uri: &Uri) -> Option<&'p File> {
    projects.iter().find_map(|project| project.get_file(uri))
}
