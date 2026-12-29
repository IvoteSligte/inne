use std::collections::HashMap;
use std::time::Instant;

use diagnostics::extract_diagnostics;
use inne::{ModulePath, Source, SourceId, Span, Token};
use semantic_tokens::extract_semantic_tokens;
use tokio::sync::RwLock;
use tower_lsp_server::jsonrpc::{self, Result};
use tower_lsp_server::ls_types::*;
use tower_lsp_server::{Client, LanguageServer, LspService, Server};

mod diagnostics;
mod project;
pub mod search;
mod semantic_tokens;

use project::{File, Project, find_root, get_file, uri_to_path};

const MAX_SEMANTIC_TOKENS_LISTS: usize = 3;

// TODO: format-on-save
// TODO: watch project files that the client has not opened; with workspace/didChangeWatchedFiles
// TODO: reopen project if the user changes the project name in Project.toml while the language server is running
//       since it invalidates existing Sources' ModulePaths

// NOTE: The LSP protocol uses UTF-16 by default, so care should be taken when counting characters.

/// Token types. Must be the same as in the [SemanticTokenLegend].
mod tt {
    pub const KEYWORD: u32 = 0;
    pub const OPERATOR: u32 = 1;
    pub const NUMBER: u32 = 2;
    pub const VARIABLE: u32 = 3;
    pub const STRING: u32 = 4;
    pub const FUNCTION: u32 = 5;
    pub const PARAMETER: u32 = 6;
    pub const TYPE: u32 = 7;
    pub const COMMENT: u32 = 8;
    pub const DELIMITER: u32 = 9;
    pub const STRUCT: u32 = 10;
    pub const PROPERTY: u32 = 11;
    pub const ENUM_MEMBER: u32 = 12;
    pub const NAMESPACE: u32 = 13;
    pub const DECORATOR: u32 = 14;
}

pub fn position_at_end(source: &str, line: &mut u32, character: &mut u32) -> Position {
    for c in source.chars() {
        if c == '\n' {
            *line += 1;
            *character = 0;
        } else if c != '\r' {
            *character += 1;
        }
    }
    Position {
        line: *line,
        character: *character,
    }
}

pub fn offset_at_position(source: &str, position: Position) -> Option<usize> {
    if position.line == 0 && position.character == 0 {
        return Some(0);
    }
    let mut line = 0;
    let mut character = 0;
    let mut byte = 0;
    for c in source.chars() {
        if c == '\n' {
            line += 1;
            character = 0;
        } else if c != '\r' {
            character += 1;
        }
        byte += c.len_utf8();
        if line == position.line && character == position.character {
            return Some(byte);
        }
        if line > position.line {
            break;
        }
    }
    None
}

pub fn span_to_ls_range(source: &str, span: Span) -> Range {
    let mut line = 0;
    let mut character = 0;
    let start = position_at_end(&source[..span.start], &mut line, &mut character);
    let end = position_at_end(&source[span.start..span.end], &mut line, &mut character);
    Range { start, end }
}

struct Backend {
    client: Client,
    projects: RwLock<Vec<Project>>,
}

impl LanguageServer for Backend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::INCREMENTAL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions::default()),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: SemanticTokensLegend {
                                token_types: vec![
                                    SemanticTokenType::KEYWORD,
                                    SemanticTokenType::OPERATOR,
                                    SemanticTokenType::NUMBER,
                                    SemanticTokenType::VARIABLE,
                                    SemanticTokenType::STRING,
                                    SemanticTokenType::FUNCTION,
                                    SemanticTokenType::PARAMETER,
                                    SemanticTokenType::TYPE,
                                    SemanticTokenType::COMMENT,
                                    SemanticTokenType::new("delimiter"),
                                    SemanticTokenType::STRUCT,
                                    SemanticTokenType::PROPERTY,
                                    SemanticTokenType::ENUM_MEMBER,
                                    SemanticTokenType::NAMESPACE,
                                    SemanticTokenType::DECORATOR,
                                ],
                                token_modifiers: Vec::new(),
                            },
                            full: Some(SemanticTokensFullOptions::Delta { delta: Some(true) }),
                            ..Default::default()
                        },
                    ),
                ),
                document_formatting_provider: Some(OneOf::Left(true)),
                document_highlight_provider: Some(OneOf::Left(true)),
                references_provider: Some(OneOf::Left(true)),
                ..Default::default()
            },
            ..Default::default()
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "server initialized!")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        eprintln!("Received did_open event.");
        let uri = params.text_document.uri;
        let text = params.text_document.text;
        let version = params.text_document.version;
        let Some(full_path) = uri_to_path(&uri) else {
            eprintln!("The provided URI is not a file: '{}'", uri.as_str());
            return;
        };
        let Some(root_path) = find_root(&full_path) else {
            eprintln!(
                "Could not find project root for newly opened file: '{}'",
                full_path.display()
            );
            return;
        };
        let mut projects = self.projects.write().await;
        for project in projects.iter_mut() {
            if let Some(file) = project.get_file_mut(&uri) {
                file.source.text = text;
                file.version = Some(version);
                eprintln!("Updated file: '{}'", uri.as_str());
                self.publish_diagnostics(project).await;
                return;
            }
        }
        if let Some(mut project) = Project::new(root_path.clone()) {
            match project.files.iter_mut().find(|file| file.uri == uri) {
                Some(file) => {
                    file.source.text = text;
                    file.version = Some(version);
                    eprintln!("Created project containing new file: '{}'", uri.as_str());
                }
                None => {
                    eprintln!(
                        "Could not find file at '{}' in the newly loaded project. Creating new virtual file.",
                        full_path.display(),
                    );
                    let path = inne::strip_extension(
                        &full_path
                            .strip_prefix(root_path.parent().unwrap())
                            .unwrap()
                            .to_str()
                            .expect("Invalid unicode path"),
                    );
                    let source = Source {
                        module_path: ModulePath::new(&project.name, path),
                        full_path,
                        text,
                    };
                    project.files.push(File::new(&uri, source, Some(version)));
                }
            }
            self.publish_diagnostics(&mut project).await;
            projects.push(project);
        }
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        eprintln!("Received did_change event.");
        let start_instant = Instant::now();
        let uri = params.text_document.uri;
        let mut projects = self.projects.write().await;
        let Some(project) = projects
            .iter_mut()
            .find(|project| project.get_file(&uri).is_some())
        else {
            eprintln!(
                "ERROR: Unopened file received did_change notification: '{}'",
                uri.as_str()
            );
            return;
        };
        let file = project.get_file_mut(&uri).unwrap();
        let new_version = params.text_document.version;
        if file.version.is_some_and(|version| version >= new_version) {
            return;
        }
        let text = &mut file.source.text;
        for change in params.content_changes {
            match change.range {
                Some(range) => {
                    assert!(range.start <= range.end);
                    let Some((start, end)) = offset_at_position(text, range.start)
                        .zip(offset_at_position(text, range.end))
                    else {
                        eprintln!("ERROR: Invalid change range: {range:?}");
                        return;
                    };
                    text.replace_range(start..end, &change.text);
                }
                None => *text = change.text,
            }
        }
        file.version = Some(new_version);
        let end_instant = Instant::now();
        eprintln!(
            "Updated file ({:?}): '{}'",
            end_instant - start_instant,
            file.source.module_path
        );
        self.publish_diagnostics(project).await;
    }

    async fn completion(&self, _: CompletionParams) -> Result<Option<CompletionResponse>> {
        // TODO

        Ok(Some(CompletionResponse::Array(vec![
            CompletionItem::new_simple("Hello".to_string(), "Some detail".to_string()),
            CompletionItem::new_simple("Bye".to_string(), "More detail".to_string()),
        ])))
    }

    async fn hover(&self, _: HoverParams) -> Result<Option<Hover>> {
        // TODO: show type and docstring in hover window
        Ok(Some(Hover {
            contents: HoverContents::Scalar(MarkedString::String("You're hovering!".to_string())),
            range: None,
        }))
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        eprintln!("Semantic tokens (full) requested.");
        let uri = &params.text_document.uri;
        let projects_guard = self.projects.read().await;
        let Some(file) = get_file(&projects_guard, uri) else {
            eprintln!("Semantic tokens: File '{}' is not open.", uri.as_str());
            return Ok(None); // TODO: file-not-open error
        };
        let Some(tokens) = extract_semantic_tokens(file) else {
            return Ok(None);
        };
        let result_id = file
            .version
            .expect("Requested semantic tokens for an unopened file")
            .to_string();

        drop(projects_guard); // Prevent permanent stall caused by trying to write while guard is held
        self.store_semantic_tokens(uri, result_id.clone(), tokens.clone())
            .await;
        Ok(Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: Some(result_id),
            data: tokens,
        })))
    }

    async fn semantic_tokens_full_delta(
        &self,
        params: SemanticTokensDeltaParams,
    ) -> Result<Option<SemanticTokensFullDeltaResult>> {
        eprintln!(
            "Semantic tokens (delta, previous_result_id {}) requested.",
            params.previous_result_id
        );
        let uri = &params.text_document.uri;
        let projects_guard = self.projects.read().await;
        let Some(file) = get_file(&projects_guard, uri) else {
            eprintln!("Semantic tokens: File '{}' is not open.", uri.as_str());
            return Ok(None); // TODO: file-not-open error
        };
        let Some(tokens) = extract_semantic_tokens(file) else {
            return Ok(None);
        };
        let result_id = file
            .version
            .expect("Requested semantic tokens for an unopened file")
            .to_string();
        let Some((_, old_semantic_tokens)) = file.semantic_tokens.get(&params.previous_result_id)
        else {
            eprintln!(
                "Semantic tokens: previous tokens not stored for result_id '{}'",
                params.previous_result_id
            );
            drop(projects_guard); // Prevent permanent stall caused by trying to write while guard is held
            self.store_semantic_tokens(uri, result_id.clone(), tokens.clone())
                .await;
            return Ok(Some(SemanticTokensFullDeltaResult::Tokens(
                SemanticTokens {
                    result_id: Some(result_id),
                    data: tokens,
                },
            )));
        };
        let edits = semantic_tokens::compute_delta(old_semantic_tokens, &tokens);

        drop(projects_guard); // Prevent permanent stall caused by trying to write while guard is held
        self.store_semantic_tokens(uri, result_id.clone(), tokens.clone())
            .await;
        eprintln!(
            "Semantic tokens (delta, result_id {result_id}) computed {} edits",
            edits.len(),
        );
        Ok(Some(SemanticTokensFullDeltaResult::TokensDelta(
            SemanticTokensDelta {
                result_id: Some(result_id),
                edits,
            },
        )))
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let projects = self.projects.read().await;
        let file = get_file(&projects, &params.text_document.uri).unwrap();
        let mut output = String::with_capacity(file.source.text.len());
        match format::format(file.source.text.clone(), &mut output) {
            Some(Ok(())) => Ok(Some(vec![TextEdit {
                // Overwrite the entire file.
                // TODO: only report changes
                range: Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: position_at_end(&file.source.text, &mut 0, &mut 0),
                },
                new_text: output,
            }])),
            Some(Err(error)) => Err(jsonrpc::Error {
                message: format!("Failed to write to temporary string. Error: {error}").into(),
                ..jsonrpc::Error::internal_error()
            }),
            None => {
                eprintln!(
                    "Failed to format file '{}' due to parse errors.",
                    file.source.module_path
                );
                Ok(None)
            }
        }
    }

    async fn document_highlight(
        &self,
        params: DocumentHighlightParams,
    ) -> Result<Option<Vec<DocumentHighlight>>> {
        eprintln!("Requested document highlight");

        let params = params.text_document_position_params;
        let uri = params.text_document.uri;
        let position = params.position;
        let mut projects = self.projects.write().await;
        let (project, file_source) = projects
            .iter_mut()
            .find_map(|project| {
                // TODO: avoid expensive file.source clone or make file.source.text cheaper to clone
                let source = project.get_file(&uri).map(|file| file.source.clone());
                source.map(|source| (project, source))
            })
            .unwrap();
        let Some(offset) = offset_at_position(&file_source.text, position) else {
            eprintln!("Document highlight: Invalid position {:?}", position);
            return Ok(None);
        };
        let (_ctx, Some(state)) = project.compile(inne::CompilationStateConfig {
            keep_tokens: true,
            keep_hir: true,
            final_stage: inne::CompilationStage::Hir,
            ..Default::default()
        }) else {
            eprintln!(
                "Document highlight: Failed to compile project of file '{}'",
                file_source.module_path
            );
            return Ok(None);
        };
        let Some(tokens) = state.tokens.and_then(|mut tokens_for_all_files| {
            tokens_for_all_files.remove(&file_source.module_path)
        }) else {
            eprintln!(
                "Document highlight: Failed to tokenize file '{}'",
                file_source.module_path
            );
            return Ok(None);
        };
        let Some((token, span)) = search::tokens_find(&tokens, offset) else {
            // Valid, just no token under cursor.
            return Ok(None);
        };
        let mut highlights = vec![DocumentHighlight {
            range: span_to_ls_range(&file_source.text, span),
            kind: None,
        }];
        match token {
            Token::Ident(_) => {}
            _ if token.is_keyword() => {
                return Ok(Some(highlights));
            }
            // Valid, but currently only identifiers and keywords are highlighted.
            _ => return Ok(None),
        }
        let Some(hir) = state.hir else {
            eprintln!(
                "Document highlight: Failed to compile file '{}' to HIR",
                file_source.module_path
            );
            return Ok(Some(highlights));
        };
        let ids = search::extract_idents(&hir);
        // Find the ID under the cursor.
        if let Some((_, id, _)) = ids.iter().find(|(id_span, _, _)| *id_span == span) {
            // Find matching IDs.
            for (other_span, other_id, _) in &ids {
                if *id == *other_id && other_span.source_id == span.source_id && *other_span != span
                {
                    // NOTE: computing span from scratch every time is inefficient for large files,
                    //       but that is not relevant for the current state of the project
                    highlights.push(DocumentHighlight {
                        range: span_to_ls_range(&file_source.text, *other_span),
                        kind: None,
                    });
                }
            }
        }
        Ok(Some(highlights))
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        eprintln!("Requested references");

        let include_declaration = params.context.include_declaration;
        let params = params.text_document_position;
        let uri = params.text_document.uri;
        let position = params.position;
        let mut projects = self.projects.write().await;
        let (project, file_source) = projects
            .iter_mut()
            .find_map(|project| {
                // TODO: avoid expensive file.source clone or make file.source.text cheaper to clone
                let source = project.get_file(&uri).map(|file| file.source.clone());
                source.map(|source| (project, source))
            })
            .unwrap();
        let Some(offset) = offset_at_position(&file_source.text, position) else {
            eprintln!("References: Invalid position {:?}", position);
            // TODO: error
            return Ok(None);
        };
        let (ctx, Some(state)) = project.compile(inne::CompilationStateConfig::only_hir()) else {
            eprintln!(
                "Document highlight: Failed to compile project of file '{}'",
                file_source.module_path
            );
            return Ok(None);
        };
        let Some(hir) = state.hir else {
            eprintln!(
                "References: Failed to compile file '{}' to HIR",
                file_source.module_path
            );
            // TODO: error
            return Ok(None);
        };
        let target_source_id = ctx.sources.find(&file_source.module_path).unwrap();
        let idents = search::extract_idents(&hir);
        let Some(&(_, ident_under_cursor, _)) = idents.iter().find(|(ident_span, _, _)| {
            ident_span.source_id == target_source_id && ident_span.contains(offset)
        }) else {
            eprintln!("References: No searchable identifier found under cursor");
            return Ok(None);
        };
        let source_id_to_file = project
            .files
            .iter()
            .map(|file| (ctx.sources.find(&file_source.module_path).unwrap(), file))
            .collect::<HashMap<SourceId, _>>();
        let mut references = Vec::new();
        for (span, ident, is_def) in idents {
            if ident == ident_under_cursor && (!is_def || include_declaration) {
                let file = source_id_to_file[&span.source_id];
                references.push(Location {
                    uri: file.uri.clone(),
                    range: span_to_ls_range(&file_source.text, span),
                });
            }
        }
        Ok(Some(references))
    }

    // TODO: textDocument/symbol
    // TODO: textDocument/documentSymbol (required to make textDocument/references work in emacs)
    // TODO: textDocument/definition
}

impl Backend {
    async fn publish_diagnostics(&self, project: &mut Project) {
        eprintln!("Extracting diagnostics");
        for (file, diagnostics) in extract_diagnostics(project) {
            self.client
                .publish_diagnostics(file.uri.clone(), diagnostics, file.version)
                .await;
        }
    }

    async fn store_semantic_tokens(
        &self,
        file_uri: &Uri,
        result_id: String,
        tokens: Vec<SemanticToken>,
    ) {
        for project in self.projects.write().await.iter_mut() {
            let Some(file) = project.get_file_mut(file_uri) else {
                continue;
            };
            let map = &mut file.semantic_tokens;
            if map.len() > MAX_SEMANTIC_TOKENS_LISTS {
                let (oldest_key, _) = map
                    .iter()
                    .min_by_key(|(_, (timestamp, _))| timestamp)
                    .unwrap();
                map.remove(&oldest_key.clone());
            }
            map.insert(result_id.clone(), (Instant::now(), tokens.clone()));
        }
    }
}

#[tokio::main]
async fn main() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::new(|client| Backend {
        client,
        projects: RwLock::new(Vec::new()),
    });
    Server::new(stdin, stdout, socket).serve(service).await;
}
