use parser::{LexError, ParseError, SourceId};

use ariadne::{Color, FnCache, Label, Report, ReportKind, Source};

pub use parser::{Context, Span};

#[derive(Debug)]
pub struct Error {
    pub message: String,
    pub span: Span,
    pub contexts: Vec<(String, Span)>,
}

impl Error {
    pub fn new(message: impl ToString, span: Span) -> Self {
        Self::new_with_contexts(message, span, Vec::new())
    }

    pub fn new_with_context(
        message: impl ToString,
        span: Span,
        context_message: impl ToString,
        context_span: Span,
    ) -> Self {
        Self::new_with_contexts(
            message,
            span,
            vec![(context_message.to_string(), context_span)],
        )
    }

    pub fn new_with_contexts(
        message: impl ToString,
        span: Span,
        contexts: Vec<(String, Span)>,
    ) -> Self {
        Self {
            message: message.to_string(),
            span,
            contexts,
        }
    }

    pub fn from_lex_error((message, span): LexError) -> Self {
        Self::new(format!("{message}"), span)
    }

    pub fn from_parse_error((message, span): ParseError) -> Self {
        Self::new(message, span)
    }

    pub fn source(&self) -> SourceId {
        self.span.source_id
    }

    /// Requires an activate [Context]
    pub fn eprint(&self, ctx: &Context) {
        let sources = FnCache::new(
            (move |id| Err(format!("Failed to fetch source '{}'", id))) as fn(&_) -> _,
        )
        .with_sources(
            std::iter::once(self.span.source_id)
                .chain(self.contexts.iter().map(|(_, span)| span.source_id))
                .map(|source_id| {
                    debug_assert_ne!(source_id, SourceId::DEFAULT);
                    let source = &ctx.sources[source_id];
                    (
                        source.full_path_string(),
                        Source::from(source.text.as_str()),
                    )
                })
                .collect(),
        );
        let path = ctx.sources[self.span.source_id].full_path_string();

        Report::build(ReportKind::Error, (path.clone(), self.span.range()))
            .with_config(ariadne::Config::new().with_index_type(ariadne::IndexType::Byte))
            .with_message(&self.message)
            .with_label(
                Label::new((path, self.span.range()))
                    .with_message(&self.message)
                    .with_color(Color::Red),
            )
            .with_labels(self.contexts.iter().map(|(message, span)| {
                let path = ctx.sources[span.source_id].full_path_string();
                Label::new((path, span.range()))
                    .with_message(message)
                    .with_color(Color::Yellow)
            }))
            .finish()
            .eprint(sources)
            .unwrap()
    }
}

/// Helper type for managing error messages.
pub struct Errors {
    inner: Vec<Error>,
}

impl Errors {
    pub fn new() -> Self {
        Self { inner: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn add(&mut self, message: impl ToString, span: Span) {
        self.inner.push(Error::new(message, span));
    }

    pub fn add_with_contexts(
        &mut self,
        message: impl ToString,
        span: Span,
        contexts: Vec<(String, Span)>,
    ) {
        self.inner
            .push(Error::new_with_contexts(message, span, contexts));
    }

    pub fn add_with_context(
        &mut self,
        message: impl ToString,
        span: Span,
        context_message: impl ToString,
        context_span: Span,
    ) {
        self.inner.push(Error::new_with_context(
            message,
            span,
            context_message,
            context_span,
        ))
    }

    pub fn into_inner(self) -> Vec<Error> {
        self.inner
    }
}
