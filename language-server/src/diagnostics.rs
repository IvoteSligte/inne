use std::{collections::HashMap, time::Instant};

use crate::{File, Project, position_at_end};
use inne::{Context, Error, SourceId};
use tower_lsp_server::ls_types::*;

pub fn extract_diagnostics(project: &mut Project) -> Vec<(&File, Vec<Diagnostic>)> {
    let start_instant = Instant::now();
    let (ctx, project_errors) = project.analyze();
    let end_instant = Instant::now();
    let duration = end_instant - start_instant;
    eprintln!(
        "Extracted {} diagnostics ({duration:?}) for project",
        project_errors.len(),
    );
    group_errors_by_file(&ctx, &project.files, project_errors)
        .into_iter()
        .map(|(file, errors)| (file, errors_to_diagnostics(&ctx, errors)))
        .collect()
}

fn errors_to_diagnostics(ctx: &Context, mut errors: Vec<Error>) -> Vec<Diagnostic> {
    ctx.with(|| {
        errors.sort_by_key(|error| error.span.start);
        let mut line = 0u32;
        let mut character = 0u32;
        let mut offset = 0usize;
        errors
            .into_iter()
            .filter_map(|error| {
                if error.span.start < offset {
                    eprintln!("WARN: Overlapping diagnostics. The previous diagnostic ended at {offset}, but this one starts at {}", error.span.start);
                    return None;
                }
                error.source().with(|source| {
                    let start = position_at_end(
                        &source.text[offset..error.span.start],
                        &mut line,
                        &mut character,
                    );
                    let end = position_at_end(
                        &source.text[error.span.start..error.span.end],
                        &mut line,
                        &mut character,
                    );
                    offset = error.span.end;
                    Some(Diagnostic {
                        range: Range { start, end },
                        severity: Some(DiagnosticSeverity::ERROR),
                        message: error.message,
                        // related_information: todo!(), // TODO: error.contexts
                        ..Default::default()
                    })
                })
            })
            .collect::<Vec<_>>()
    })
}

fn group_errors_by_file<'file, 'src>(
    ctx: &Context,
    files: &'file [File],
    errors: Vec<Error>,
) -> Vec<(&'file File, Vec<Error>)> {
    let mut source_map = HashMap::<SourceId, Vec<Error>>::new();
    for error in errors {
        source_map
            .entry(error.span.source_id)
            .or_default()
            .push(error);
    }
    files
        .iter()
        .filter_map(|file| {
            let Some(source_id) = ctx.sources.find(&file.source.module_path) else {
                eprintln!(
                    "WARN: No known source for module path {}. Sources: [{}]",
                    file.source.module_path,
                    ctx.sources
                        .iter()
                        .map(|(_, source)| format!("{}", source.module_path))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                return None;
            };
            let errors = source_map.remove(&source_id).unwrap_or_default();
            Some((file, errors))
        })
        .collect()
}
