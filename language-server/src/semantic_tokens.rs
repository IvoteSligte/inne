use std::{collections::BTreeMap, time::Instant};

use inne::ast::*;
use inne::*;
use tower_lsp_server::ls_types::{SemanticToken, SemanticTokensEdit};

use crate::{File, position_at_end};

use super::tt;

pub fn extract_semantic_tokens(file: &File) -> Option<Vec<SemanticToken>> {
    let start_instant = Instant::now();
    let mut ctx = Context::new();
    let source_id = ctx.sources.add(file.source.clone());
    let (Some(tokens), _) = inne::lex(&mut ctx, source_id) else {
        eprintln!(
            "Semantic tokens: Failed to lex file '{}'.",
            file.module_path
        );
        return None;
    };
    // First pass reports tokens according to tokens.
    // Using a BTreeMap instead of HashMap to ensure ordering is retained.
    let mut semantic_tokens = ctx.with(|| {
        BTreeMap::from_iter(tokens.iter().filter_map(|(token, span)| {
            let token_type = match token {
                Token::Ident(ident) => ident.with(guess_ident_token_type),
                Token::Int(_) | Token::Bool(_) => tt::NUMBER,
                Token::String(_)
                | Token::StringStart(_)
                | Token::StringMiddle(_)
                | Token::StringEnd(_)
                | Token::Char(_) => tt::STRING,
                _ if token.is_keyword() => tt::KEYWORD,
                _ if token.is_operator() => tt::OPERATOR,
                _ if token.is_delimiter() => tt::DELIMITER,
                Token::Comment(_) => tt::COMMENT,
                _ => return None,
            };
            Some((span.start, (*span, token_type)))
        }))
    });
    // Second pass overrides identifiers with their specialised types (if applicable)
    if let (Some(parse_tree), _) = inne::parse(&ctx, source_id, tokens) {
        let mut r#override = Override(&mut semantic_tokens);
        for stmt in &parse_tree.stmts {
            r#override.stmt(stmt);
        }
    } else {
        // TODO: Backup pass that uses token-only heuristics to determine token type.
        //       Example: `function(` makes `function` tt::FUNCTION.

        eprintln!(
            "Semantic tokens: Failed to parse file '{}'.",
            file.module_path
        );
    }
    let data =
        to_semantic_tokens(&file.source.text, semantic_tokens.into_values()).collect::<Vec<_>>();
    let end_instant = Instant::now();
    let duration = end_instant - start_instant;
    eprintln!(
        "Semantic tokens ({duration:?}, version {:?}) provided {} tokens.",
        file.version,
        data.len()
    );
    Some(data)
}

/// Guesses the token type of an identifier based on its casing.
fn guess_ident_token_type(ident: &str) -> u32 {
    if ident.chars().any(char::is_uppercase) {
        if ident.chars().any(char::is_lowercase) || ident.len() == 1 && ident != "N" {
            tt::TYPE
        } else {
            tt::NUMBER // token type used for constants
        }
    } else {
        tt::VARIABLE
    }
}

struct Override<'a>(&'a mut BTreeMap<usize, (Span, u32)>);

impl Override<'_> {
    fn set(&mut self, token_type: u32, span: Span) {
        debug_assert!(self.0.contains_key(&span.start));
        self.0.insert(span.start, (span, token_type));
    }

    fn stmt(&mut self, stmt: &parser::Stmt) {
        for attr in &stmt.attrs {
            self.set(tt::DECORATOR, attr.name.1);
            for arg in &attr.args {
                self.set(tt::DECORATOR, arg.1);
            }
        }
        match &stmt.kind {
            StmtKind::Func(Func {
                name,
                generics,
                params,
                return_type,
                body,
            }) => {
                self.set(tt::FUNCTION, name.1);
                for generic in generics {
                    self.r#type(generic.1);
                }
                for param in params {
                    self.set(tt::PARAMETER, param.name.1);
                    self.r#type(param.r#type.1);
                }
                if let Some((_, type_span)) = return_type {
                    self.r#type(*type_span);
                }
                self.block(body);
            }
            StmtKind::EnumStruct(EnumStruct {
                name,
                generics,
                variants,
                fields,
            }) => {
                self.set(tt::STRUCT, name.1);
                for generic in generics {
                    self.r#type(generic.1);
                }
                for Variant { name, payload } in variants {
                    self.set(tt::ENUM_MEMBER, name.1);
                    if let Some(payload) = payload.as_ref() {
                        self.r#type(payload.1);
                    }
                }
                for Field { name, r#type } in fields {
                    self.set(tt::PROPERTY, name.1);
                    self.r#type(r#type.1);
                }
            }
            StmtKind::Global(Global { name: _, value }) => {
                self.expr(value);
            }
            StmtKind::VarDef(VarDef { name: _, value }) => {
                self.expr(value);
            }
            StmtKind::Expr(expr) => self.expr(expr),
            StmtKind::Assign(Assign {
                target,
                op: _,
                value,
            }) => {
                self.expr(target);
                self.expr(value);
            }
            StmtKind::If(If {
                cond,
                then,
                else_ifs,
                r#else,
            }) => {
                self.expr(cond);
                self.block(then);
                for (cond, then) in else_ifs {
                    self.expr(cond);
                    self.block(then);
                }
                if let Some(r#else) = r#else {
                    self.block(r#else);
                }
            }
            StmtKind::Match(Match { expr, arms }) => {
                self.expr(expr);
                for MatchArm { pattern, body } in arms {
                    self.pattern(pattern);
                    self.block(body);
                }
            }
            StmtKind::For(For { var: _, iter, body }) => {
                self.expr(iter);
                self.block(body);
            }
            StmtKind::While(While { cond, body }) => {
                self.expr(cond);
                self.block(body);
            }
            StmtKind::Loop(Loop { body }) => self.block(body),
            StmtKind::Return((Some(expr), _)) => self.expr(expr),
            StmtKind::Return((None, _)) => {}
            StmtKind::Break(_) => {}
            StmtKind::Continue(_) => {}
            StmtKind::Import(Import { path, items: _ }) => {
                for (_, span) in &path.0 {
                    self.set(tt::NAMESPACE, *span);
                }
                // Not enough information in the AST to set the token types of items,
                // so use the default.
            }
        }
    }

    fn block(&mut self, body: &Vec<Stmt>) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match pattern {
            Pattern::Variant { name, payload } => {
                self.set(tt::ENUM_MEMBER, name.1);
                if let Some(payload_name) = payload {
                    self.set(tt::VARIABLE, payload_name.1);
                }
            }
        }
    }

    fn expr(&mut self, (expr, span): &SpannedExpr) {
        match expr {
            Expr::Binary(Binary { left, op: _, right }) => {
                self.expr(left);
                self.expr(right);
            }
            Expr::Unary(Unary { op: _, expr }) => self.expr(expr),
            Expr::Call(Call { name, args }) => {
                self.set(tt::FUNCTION, name.1);
                for arg in args {
                    self.expr(arg);
                }
            }
            Expr::Var(_) => {} // VARIABLE is the default
            Expr::Int(_) => {}
            Expr::Bool(_) => {}
            Expr::String(_) => {}
            Expr::Char(_) => {}
            Expr::Range(Range { start, end }) => {
                self.expr(start);
                self.expr(end);
            }
            Expr::EmptyList(_) => {
                self.r#type(Span::new(span.start + 1, span.end - 1, span.source_id))
            }
            Expr::List(List { elements }) => elements.iter().for_each(|item| self.expr(&item)),
            Expr::EmptyMap(_) => {
                self.r#type(Span::new(span.start + 1, span.end - 1, span.source_id));
            }
            Expr::Map(Map { pairs }) => pairs.iter().for_each(|Pair { key, value }| {
                self.expr(key);
                self.expr(value);
            }),
            Expr::Index(Index { expr, index }) => {
                self.expr(&expr);
                self.expr(&index);
            }
            Expr::EnumStructLiteral(EnumStructLiteral {
                name,
                variant,
                fields,
            }) => {
                self.set(tt::STRUCT, name.1);
                if let Some(VariantLiteral { name, payload }) = variant {
                    self.set(tt::ENUM_MEMBER, name.1);
                    if let Some(payload) = payload.as_ref() {
                        self.expr(payload);
                    }
                }
                for FieldLiteral { name, value } in fields {
                    self.set(tt::PROPERTY, name.1);
                    self.expr(value);
                }
            }
            Expr::Member(Member { expr, member }) => {
                self.expr(expr);
                self.set(tt::PROPERTY, member.1);
            }
            Expr::FormatString(FormatString {
                segments,
                end_text: _,
            }) => {
                for (_, expr) in segments {
                    self.expr(expr);
                }
            }
        }
    }

    fn r#type(&mut self, span: Span) {
        // overrides < and > as tt::DELIMITER and idents as tt::TYPE
        self.0
            .range_mut(span.range())
            .for_each(|(_, (_, token_type))| {
                if *token_type == tt::VARIABLE || *token_type == tt::NUMBER {
                    // identifier
                    *token_type = tt::TYPE;
                } else if *token_type == tt::OPERATOR {
                    // < or >
                    *token_type = tt::DELIMITER;
                }
            });
    }
}

fn to_semantic_tokens(
    source: &str,
    tokens: impl IntoIterator<Item = (Span, u32)>,
) -> impl Iterator<Item = SemanticToken> {
    let mut start_byte = 0usize;
    tokens.into_iter().map(move |(span, token_type)| {
        let delta_position = position_at_end(&source[start_byte..span.start], &mut 0, &mut 0);
        start_byte = span.start;
        SemanticToken {
            delta_line: delta_position.line,
            delta_start: delta_position.character,
            length: (span.end - span.start) as _,
            token_type,
            token_modifiers_bitset: 0,
        }
    })
}

fn search(slice: &[SemanticToken], pattern: &[SemanticToken]) -> Option<usize> {
    for (i, chunk) in slice.chunks_exact(pattern.len()).enumerate() {
        if chunk == pattern {
            return Some(i);
        }
    }
    None
}

const PATTERN_LEN: usize = 3;
const MAX_SEARCH: usize = 10;

// TODO: aggregate consecutive edits
pub fn compute_delta<'a>(old: &[SemanticToken], new: &[SemanticToken]) -> Vec<SemanticTokensEdit> {
    let mut edits = Vec::new();
    let mut old_i = 0;
    let mut new_i = 0;

    let mut add_edit = |start: usize, delete_count: usize, data: Option<_>| {
        edits.push(SemanticTokensEdit {
            // These values need to be multiplied by 5 because they are written in terms of
            // integers in the flattened JSON-encoded array (5 per SemanticToken).
            start: (start * 5) as u32,
            delete_count: (delete_count * 5) as u32,
            data,
        });
    };
    loop {
        let Some(&new_token) = new.get(new_i) else {
            if old_i < old.len() {
                add_edit(old_i, old.len() - old_i, None);
            }
            break;
        };
        let Some(&old_token) = old.get(old_i) else {
            if new_i < new.len() {
                add_edit(old_i, 0, Some(new[new_i..].to_vec()));
            }
            break;
        };
        if old_token == new_token {
            old_i += 1;
            new_i += 1;
            continue;
        }
        if let Some(offset) = search(
            &old[old_i + 1..(old_i + 1 + MAX_SEARCH + PATTERN_LEN - 1).min(old.len())],
            &new[new_i..(new_i + PATTERN_LEN).min(new.len())],
        ) {
            add_edit(old_i, 1 + offset, Some(vec![new_token]));
            old_i += 1 + offset;
            new_i += 1;
            continue;
        }
        add_edit(old_i, 1, Some(vec![new_token]));
        old_i += 1;
        new_i += 1;
    }
    edits
}
