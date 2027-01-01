use crate::{Context, SourceId, Span, Spanned, SpannedToken, Token, ast::*};

// TODO: error recovery and consequently prevent duplicate error messages
// TODO: list/map/struct/enum pattern matching in variable declarations
// TODO: when an invalid token is encountered, use self.src[self.end].1 as error span if it is on the same line,
//       otherwise use a span at the end of self.src[self.end - 1]
// TODO: allow 'type' as variable name

pub type ParseError = (String, Span);

pub fn parse(
    ctx: &Context,
    source_id: SourceId,
    tokens: impl IntoIterator<Item = SpannedToken>,
) -> (Ast, Vec<ParseError>) {
    ctx.with(|| {
        let mut source = tokens
            .into_iter()
            .filter(|(token, _)| !matches!(token, Token::Comment(_)))
            .collect::<Vec<_>>();
        filter_newlines(&mut source);
        let mut parser = Parser {
            tokens: &source,
            errors: Vec::new(),
            end: 0,
            source_id,
        };
        let stmts = parser.repeated(Parser::stmt);
        // This check allows us to assume that source[parser.end] exists.
        if parser.end < source.len() && parser.errors.is_empty() {
            parser.errors.push((
                format!("Expected function, struct, variable declaration, import or expression"),
                source[parser.end].1,
            ));
        }
        (Ast { stmts }, parser.errors)
    })
}

const PARENS: (Token, Token) = (Token::LParen, Token::RParen);
const BRACKETS: (Token, Token) = (Token::LBracket, Token::RBracket);
const BRACES: (Token, Token) = (Token::LBrace, Token::RBrace);
const ANGLES: (Token, Token) = (Token::LAngle, Token::RAngle);

struct Parser<'tokens> {
    tokens: &'tokens [SpannedToken],
    errors: Vec<ParseError>,
    end: usize,
    source_id: SourceId,
}

impl<'tokens> Parser<'tokens> {
    fn atomic<T>(&mut self, func: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let saved_end = self.end;
        match func(self) {
            Some(value) => Some(value),
            None => {
                self.end = saved_end;
                None
            }
        }
    }

    /// Assumes that `func` cannot match nothing.
    fn spanned<T>(&mut self, func: impl FnOnce(&mut Self) -> Option<T>) -> Option<Spanned<T>> {
        // Assumes that `func` cannot match nothing.
        let start_span = &self.tokens.get(self.end)?.1;
        func(self).map(|value| {
            // self.src[self.end - 1] is safe because self.src.get(self.end)?
            // would return if there were no tokens.
            let end_span = self.tokens[self.end - 1].1;
            let span = start_span.union(end_span);
            (value, span)
        })
    }

    fn atomic_spanned<T>(
        &mut self,
        func: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<Spanned<T>> {
        self.atomic(|s| s.spanned(func))
    }

    /// This also parses single instances of `func`.
    fn parse_binary(
        &mut self,
        op_map: impl Fn(Token) -> Option<BinaryOp>,
        func: impl Fn(&mut Self) -> Option<SpannedExpr>,
    ) -> Option<SpannedExpr> {
        let mut left = func(self)?;
        while let Some(op) = self.take_if_map(&op_map) {
            let right = self.must("value", |_self| func(_self))?;
            let span = left.1.union(right.1);
            left = (
                Expr::Binary(Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                }),
                span,
            );
        }
        Some(left)
    }

    fn end_span(&self) -> Span {
        let Some(&(_, span)) = self
            .tokens
            .get(self.end)
            .filter(|(token, _)| *token != Token::Newline)
        else {
            // Editors struggle with underlining whitespace,
            // so place the span on the last non-whitespace token.
            let Some(&(_, last_span)) = self.tokens[..self.end]
                .iter()
                .rev()
                .find(|(token, _)| *token != Token::Newline)
            else {
                return Span::entire_source(self.source_id);
            };
            return Span {
                start: last_span.end - 1,
                ..last_span
            };
        };
        span
    }

    fn must<T>(
        &mut self,
        label: &'static str,
        func: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        let maybe = self.atomic(func);
        if maybe.is_none() && self.errors.is_empty() {
            self.errors
                .push((format!("Failed to parse {label}"), self.end_span()))
        }
        maybe
    }

    fn must_token(&mut self, token: Token) -> Option<SpannedToken> {
        let maybe = self.take_if_eq(token);
        if maybe.is_none() && self.errors.is_empty() {
            self.errors
                .push((format!("Expected token '{token}'"), self.end_span()));
        }
        maybe
    }

    fn peek(&self) -> Option<SpannedToken> {
        self.remaining().iter().copied().next()
    }

    fn remaining(&self) -> &[SpannedToken] {
        &self.tokens[self.end..]
    }

    #[must_use]
    fn take_if_map<T>(&mut self, pred: impl Fn(Token) -> Option<T>) -> Option<Spanned<T>> {
        if !self.errors.is_empty() {
            return None;
        }
        if let Some((token, span)) = self.peek()
            && let Some(value) = pred(token)
        {
            let span = span.clone();
            self.end += 1;
            Some((value, span))
        } else {
            None
        }
    }

    #[must_use]
    fn take_if(&mut self, pred: impl Fn(Token) -> bool) -> Option<SpannedToken> {
        self.take_if_map(|t| pred(t).then(|| t))
    }

    #[must_use]
    fn take_if_eq(&mut self, token: Token) -> Option<SpannedToken> {
        self.take_if(|t| t == token)
    }

    fn delimited_by<T>(
        &mut self,
        (opening, closing): (Token, Token),
        func: impl Fn(&mut Self) -> T,
    ) -> Option<T> {
        debug_assert_ne!(opening, closing); // This is basically never desirable, but an easy mistake to make.
        self.take_if_eq(opening)?;
        let value = func(self);
        let _ = self.must("closing delimiter", |s| s.take_if_eq(closing));
        Some(value)
    }

    /// This function is non-atomic.
    /// If `func` consumes a token and still returns `None`, then that token is permanently gone.
    fn repeated<T>(&mut self, func: impl Fn(&mut Self) -> Option<T>) -> Vec<T> {
        (0..).map_while(|_| func(self)).collect()
    }

    /// This function is non-atomic.
    /// If `func` consumes a token and still returns `None`, then that token is permanently gone.
    ///
    /// Allows a trailing separator.
    fn separated_by<T>(
        &mut self,
        separator: impl Fn(Token) -> bool,
        func: impl Fn(&mut Self) -> Option<T>,
    ) -> Vec<T> {
        let Some(first) = func(self) else {
            return Vec::new();
        };
        let mut values = vec![first];
        // This greedily consumes the separator before querying `func`.
        while self.take_if(&separator).is_some()
            && let Some(value) = func(self)
        {
            values.push(value);
        }
        values
    }

    /// This function is non-atomic.
    /// If `func` consumes a token and still returns `None`, then that token is permanently gone.
    ///
    /// Parses items separated by commas or newlines.
    ///
    /// Allows a trailing comma or newline.
    fn separated_by_default<T>(&mut self, func: impl Fn(&mut Self) -> Option<T>) -> Vec<T> {
        self.separated_by(
            |token| token == Token::Comma || token == Token::Newline,
            func,
        )
    }

    // --- Inne-specific methods ---

    fn ident(&mut self) -> Option<Name> {
        let (token, span) = self.take_if(|t| matches!(t, Token::Ident(_)))?;
        match token {
            Token::Ident(name) => Some((name, span)),
            _ => unreachable!(),
        }
    }

    fn r#type(&mut self) -> Option<SpannedType> {
        self.atomic_spanned(|s| {
            let name = s.ident()?;
            let generics = s
                .delimited_by(ANGLES, |s| s.separated_by_default(Parser::r#type))
                .unwrap_or_default();
            Some(Type { name, generics })
        })
    }

    fn param(&mut self) -> Option<Param> {
        let name = self.ident()?;
        let _ = self.take_if_eq(Token::Colon);
        let is_ref = self.take_if_eq(Token::Ref).is_some();
        let r#type = self.must("parameter type", |s| s.r#type())?;
        Some(Param {
            name,
            is_ref,
            r#type,
        })
    }

    fn field(&mut self) -> Option<Field> {
        self.atomic(|s| {
            let name = s.ident()?;
            s.take_if_eq(Token::Colon)?;
            let r#type = s.must("field type", |s| s.r#type())?;
            Some(Field { name, r#type })
        })
    }

    fn variant(&mut self) -> Option<Variant> {
        self.atomic(|s| {
            let name = s.ident()?;
            let payload = s
                .delimited_by(PARENS, |s| s.must("payload type", |s| s.r#type()))
                .flatten();
            Some(Variant { name, payload })
        })
    }

    fn generics(&mut self) -> Vec<Name> {
        self.delimited_by(ANGLES, |s| s.separated_by_default(Parser::ident))
            .unwrap_or_default()
    }

    fn block(&mut self) -> Option<Vec<Stmt>> {
        self.atomic(|s| s.delimited_by(BRACES, |s| s.repeated(Parser::stmt)))
    }

    fn import(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::Import)?;
        let path = self.must("import path", |s| {
            s.spanned(|s| {
                let path = s.separated_by(|token| token == Token::Slash, |s| s.ident());
                (!path.is_empty()).then_some(path)
            })
        })?;
        let items = self.must("imported names", |s| {
            s.take_if_eq(Token::Colon)?;
            let items = s.repeated(|s| {
                let name = s.ident()?;
                let alias = match s
                    .take_if_eq(Token::As)
                    .map(|_| s.must("alias", |s| s.ident()))
                {
                    Some(alias) => Some(alias?),
                    None => None,
                };
                let _ = s.take_if_eq(Token::Comma);
                Some(ImportItem { name, alias })
            });
            (!items.is_empty()).then_some(items)
        })?;
        Some(StmtKind::Import(Import { path, items }))
    }

    fn func(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::Func)?;
        let name = self.must("function name", |s| s.ident())?;
        let generics = self.generics();
        let params = self.must("function parameters", |s| {
            s.delimited_by(PARENS, |s| s.separated_by_default(Parser::param))
        })?;
        let _ = self.take_if_eq(Token::Arrow);
        let return_type = self.r#type();
        let body = self.must("function body", |s| s.block())?;
        Some(StmtKind::Func(Func {
            name,
            generics,
            params,
            return_type,
            body,
        }))
    }

    fn type_def(&mut self) -> Option<StmtKind> {
        enum Item {
            Field(Field),
            Variant(Variant),
        }
        self.take_if_eq(Token::Type)?;
        let name = self.must("type name", |s| s.ident())?;
        let generics = self.generics();
        let items = self.must("fields and variants", |s| {
            s.delimited_by(BRACES, |s| {
                s.separated_by_default(|s| {
                    s.field()
                        .map(Item::Field)
                        .or_else(|| s.variant().map(Item::Variant))
                })
            })
        })?;
        let mut fields = Vec::new();
        let mut variants = Vec::new();
        for item in items {
            match item {
                Item::Field(field) => fields.push(field),
                Item::Variant(variant) => variants.push(variant),
            }
        }
        Some(StmtKind::EnumStruct(EnumStruct {
            name,
            generics,
            fields,
            variants,
        }))
    }

    fn global_def(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::Global)?;
        let name = self.must("global variable name", |s| s.ident())?;
        self.must("=", |s| s.take_if_eq(Token::Eq))?;
        let value = self.must("value", |s| s.expr())?;
        Some(StmtKind::Global(Global { name, value }))
    }

    fn var_def(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::Var)?;
        let name = self.must("variable name", |s| s.ident())?;
        self.must("=", |s| s.take_if_eq(Token::Eq))?;
        let value = self.must("value", |s| s.expr())?;
        Some(StmtKind::VarDef(VarDef { name, value }))
    }

    fn attr(&mut self) -> Option<Attr> {
        self.take_if_eq(Token::At)?;
        let name = self.must("attribute name", |s| s.ident())?;
        let args = self
            .delimited_by(PARENS, |s| {
                s.separated_by_default(|s| s.must("attribute argument", |s| s.ident()))
            })
            .unwrap_or_default();
        let _ = self.take_if_eq(Token::Newline);
        Some(Attr { name, args })
    }

    fn attrs(&mut self) -> Vec<Attr> {
        self.repeated(|s| s.attr())
    }

    fn r#if(&mut self) -> Option<StmtKind> {
        let (cond, then) = self.if_stmt_head()?;
        let mut else_ifs = Vec::new();
        let mut r#else = None;
        while self.take_if_eq(Token::Else).is_some() {
            if let Some(else_if) = self.if_stmt_head() {
                else_ifs.push(else_if);
            } else {
                r#else = Some(self.must("block", |s| s.block())?);
                break;
            }
        }
        Some(StmtKind::If(If {
            cond,
            then,
            else_ifs,
            r#else,
        }))
    }

    fn if_stmt_head(&mut self) -> Option<(SpannedExpr, Block)> {
        self.take_if_eq(Token::If)?;
        let cond = self.must("condition", |s| s.expr())?;
        let then = self.must("block", |s| s.block())?;
        Some((cond, then))
    }

    fn r#match(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::Match)?;
        let expr = self.must("match value", |s| s.expr())?;
        let arms = self.must("match body", |s| {
            s.delimited_by(BRACES, |s| {
                s.separated_by_default(|s| {
                    let pattern = s.pattern()?;
                    let body = s.must("match arm body", |s| s.block())?;
                    Some(MatchArm { pattern, body })
                })
            })
        })?;
        Some(StmtKind::Match(Match { expr, arms }))
    }

    fn pattern(&mut self) -> Option<Pattern> {
        let name = self.ident()?;
        Some(Pattern::Variant {
            name,
            payload: match self.delimited_by(PARENS, |s| s.must("name", |s| s.ident())) {
                Some(Some(payload)) => Some(payload),
                Some(None) => return None, // Error
                None => None,
            },
        })
    }

    fn r#for(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::For)?;
        let var = self.must("variable name", |s| s.ident())?;
        self.must_token(Token::In)?;
        let iter = self.must("iterable", |s| {
            let expr = s.expr()?;
            Some(if s.take_if_eq(Token::To).is_some() {
                let start = expr;
                let end = s.must("range end value", |s| s.expr())?;
                let span = start.1.union(end.1);
                (
                    Expr::Range(Range {
                        start: Box::new(start),
                        end: Box::new(end),
                    }),
                    span,
                )
            } else {
                expr
            })
        })?;
        let body = self.must("loop body", |s| s.block())?;
        Some(StmtKind::For(For { var, iter, body }))
    }

    fn r#while(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::While)?;
        let cond = self.must("condition", |s| s.expr())?;
        let body = self.must("loop body", |s| s.block())?;
        Some(StmtKind::While(While { cond, body }))
    }

    fn r#loop(&mut self) -> Option<StmtKind> {
        self.take_if_eq(Token::Loop)?;
        let body = self.must("loop body", |s| s.block())?;
        Some(StmtKind::Loop(Loop { body }))
    }

    fn assign(&mut self) -> Option<StmtKind> {
        // Atomic because both assign and expr start with an expression.
        self.atomic(|s| {
            let target = s.expr()?;
            let op = s.take_if_map(|token| match token {
                Token::Eq => Some(AssignOp::Assign),
                Token::PlusEq => Some(AssignOp::Add),
                Token::MinusEq => Some(AssignOp::Sub),
                Token::StarEq => Some(AssignOp::Mul),
                Token::SlashEq => Some(AssignOp::Div),
                Token::PercentEq => Some(AssignOp::Mod),
                _ => None,
            })?;
            let value = s.must("value", |s| s.expr())?;
            Some(StmtKind::Assign(Assign { target, op, value }))
        })
    }

    fn stmt(&mut self) -> Option<Stmt> {
        let attrs = self.attrs();
        let kind = match attrs.is_empty() {
            true => self.stmt_kind(),
            // There may not be any stray attributes.
            false => self.must("statement", |s| s.stmt_kind()),
        }?;
        Some(Stmt { attrs, kind })
    }

    fn stmt_kind(&mut self) -> Option<StmtKind> {
        let stmt_kind = self
            .import()
            .or_else(|| self.func())
            .or_else(|| self.type_def())
            .or_else(|| self.global_def())
            .or_else(|| self.var_def())
            .or_else(|| self.r#if())
            .or_else(|| self.r#match())
            .or_else(|| self.r#for())
            .or_else(|| self.r#while())
            .or_else(|| self.r#loop())
            .or_else(|| self.assign())
            .or_else(|| self.expr().map(StmtKind::Expr))
            .or_else(|| {
                let (_, start_span) = self.take_if_eq(Token::Return)?;
                let value = self.atomic(|s| s.expr());
                let span = start_span.union(self.end_span());
                Some(StmtKind::Return((value, span)))
            })
            .or_else(|| {
                let (_, span) = self.take_if_eq(Token::Continue)?;
                Some(StmtKind::Continue(span))
            })
            .or_else(|| {
                let (_, span) = self.take_if_eq(Token::Break)?;
                Some(StmtKind::Break(span))
            })?;
        if self.peek().is_some_and(|(token, _)| token != Token::RBrace) {
            self.take_if_eq(Token::Newline)?;
        }
        Some(stmt_kind)
    }

    fn call(&mut self) -> Option<SpannedExpr> {
        self.atomic_spanned(|s| {
            let name = s.ident()?;
            let args = s.delimited_by(PARENS, |s| s.separated_by_default(Parser::expr))?;
            Some(Expr::Call(Call { name, args }))
        })
    }

    // TODO: make specifying more than one type instead of [<type>] report a nice error message
    fn list(&mut self) -> Option<SpannedExpr> {
        self.atomic_spanned(|s| {
            s.delimited_by(BRACKETS, |s| {
                let elements = s.separated_by_default(Parser::expr);
                if elements.is_empty()
                    && let Some(element_type) = s.delimited_by(ANGLES, Parser::r#type).flatten()
                {
                    Expr::EmptyList(EmptyList { element_type })
                } else {
                    Expr::List(List { elements })
                }
            })
        })
    }

    // TODO: make specifying only one type instead of {<key, value>} report a nice error message
    fn map(&mut self) -> Option<SpannedExpr> {
        self.atomic_spanned(|s| {
            s.delimited_by(BRACES, |s| {
                let pairs = s.separated_by_default(|s| s.pair());
                if pairs.is_empty()
                    && let Some((key_type, value_type)) = s
                        .delimited_by(ANGLES, |s| {
                            let key = s.r#type()?;
                            let _ = s.take_if(|t| t == Token::Comma || t == Token::Colon);
                            let value = s.r#type()?;
                            Some((key, value))
                        })
                        .flatten()
                {
                    Expr::EmptyMap(EmptyMap {
                        key_type,
                        value_type,
                    })
                } else {
                    Expr::Map(Map { pairs })
                }
            })
        })
    }

    fn pair(&mut self) -> Option<Pair> {
        // Both pairs and enum structs accept 'alpha:beta' syntax,
        // so try parsing 'alpha' as var first and only try more complex
        // expressions like enum struct when that fails.
        self.atomic(|s| {
            let key = s.var()?;
            s.must("':'", |s| s.take_if_eq(Token::Colon))?;
            let value = s.expr()?;
            Some(Pair { key, value })
        })
        .or_else(|| {
            self.atomic(|s| {
                let key = s.expr()?;
                s.must("':'", |s| s.take_if_eq(Token::Colon))?;
                let value = s.must("value", |s| s.expr())?;
                Some(Pair { key, value })
            })
        })
    }

    fn enum_struct_literal(&mut self) -> Option<SpannedExpr> {
        self.atomic_spanned(|s| {
            let name = s.ident()?;
            let variant = s.variant_literal_suffix();
            let fields = s.struct_literal_suffix();
            if variant.is_none() && fields.is_none() {
                return None;
            }
            Some(Expr::EnumStructLiteral(EnumStructLiteral {
                name,
                variant,
                fields: fields.unwrap_or(Vec::new()),
            }))
        })
    }

    fn variant_literal_suffix(&mut self) -> Option<VariantLiteral> {
        self.atomic(|s| {
            s.take_if_eq(Token::Colon)?;
            let name = s.ident()?;
            let payload = s.delimited_by(PARENS, Parser::expr).flatten().map(Box::new);
            Some(VariantLiteral { name, payload })
        })
    }

    fn struct_literal_suffix(&mut self) -> Option<Vec<FieldLiteral>> {
        self.atomic(|s| {
            s.take_if_eq(Token::Colon)?;
            s.delimited_by(BRACES, |s| {
                s.separated_by_default(|s| {
                    let name = s.ident()?;
                    let value = match s.take_if_eq(Token::Colon) {
                        Some(_) => s.expr()?,
                        // Shorthand for when the field has the same name as its value
                        None => (Expr::Var(name.0), name.1),
                    };
                    Some(FieldLiteral { name, value })
                })
            })
        })
    }

    fn format_string(&mut self) -> Option<SpannedExpr> {
        self.spanned(|s| {
            let text = s.take_if_map(|token| match token {
                Token::StringStart(text) => Some(text.clone()),
                _ => None,
            })?;
            let expr = s.must("value", |s| s.expr())?;
            let mut segments = vec![(text, expr)];
            while let Some(text) = s.take_if_map(|token| match token {
                Token::StringMiddle(text) => Some(text.clone()),
                _ => None,
            }) {
                let expr = s.must("value", |s| s.expr())?;
                segments.push((text, expr));
            }
            let end_text = s.must("format string end", |s| {
                s.take_if_map(|token| match token {
                    Token::StringEnd(text) => Some(text.clone()),
                    _ => None,
                })
            })?;
            Some(Expr::FormatString(FormatString { segments, end_text }))
        })
    }

    fn atom(&mut self) -> Option<SpannedExpr> {
        self.call()
            .or_else(|| self.list())
            .or_else(|| self.map())
            .or_else(|| self.enum_struct_literal())
            .or_else(|| self.delimited_by(PARENS, Parser::expr).flatten())
            .or_else(|| self.format_string())
            .or_else(|| {
                self.take_if_map(|token| {
                    Some(match token {
                        Token::Ident(name) => Expr::Var(name),
                        Token::Int(int) => Expr::Int(int),
                        Token::Bool(bool) => Expr::Bool(bool),
                        Token::Char(char) => Expr::Char(char),
                        Token::String(string) => Expr::String(string),
                        _ => return None,
                    })
                })
            })
    }

    fn var(&mut self) -> Option<SpannedExpr> {
        self.take_if_map(|token| match token {
            Token::Ident(name) => Some(Expr::Var(name)),
            _ => None,
        })
    }

    fn index_or_member_or_atom(&mut self) -> Option<SpannedExpr> {
        let mut left = self.atom()?;
        loop {
            if let Some((index, _)) =
                self.atomic_spanned(|s| s.delimited_by(BRACKETS, |s| s.expr()).flatten())
            {
                let span = left.1.union(index.1);
                left = (
                    Expr::Index(Index {
                        expr: Box::new(left),
                        index: Box::new(index),
                    }),
                    span,
                );
                continue;
            }
            if let Some((member, _)) =
                self.atomic_spanned(|s| s.take_if_eq(Token::Dot).and_then(|_| s.ident()))
            {
                let span = left.1.union(member.1);
                left = (
                    Expr::Member(Member {
                        expr: Box::new(left),
                        member,
                    }),
                    span,
                );
                continue;
            }
            break;
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<SpannedExpr> {
        self.atomic_spanned(|s| {
            let op = s.take_if_map(|t| match t {
                Token::Minus => Some(UnaryOp::Neg),
                Token::Not => Some(UnaryOp::Not),
                _ => None,
            })?;
            let expr = Box::new(s.must("value", |s| s.index_or_member_or_atom())?);
            Some(Expr::Unary(Unary { op, expr }))
        })
    }

    fn unary_or_index_or_member_or_atom(&mut self) -> Option<SpannedExpr> {
        self.unary().or_else(|| self.index_or_member_or_atom())
    }

    fn binary_or_unary_or_index_or_member_or_atom(&mut self) -> Option<SpannedExpr> {
        macro_rules! parser {
            ($name:ident, match { $($tok:ident => $op:ident),*$(,)? }, $prev:expr$(,)?) => {
                fn $name(s: &mut Parser<'_>) -> Option<SpannedExpr> {
                    s.parse_binary(
                        |op| match op {
                            $(Token::$tok => Some(BinaryOp::$op),)*
                            _ => None,
                        },
                        $prev,
                    )
                }
            };
        }
        parser!(
            product,
            match { Star => Mul, Slash => Div, Percent => Mod },
            |s| s.unary_or_index_or_member_or_atom(),
        );
        parser!(sum, match { Plus => Add, Minus => Sub }, product);
        parser!(ordering, match { LAngle => Lt, LAngleEq => Leq, RAngle => Gt, RAngleEq => Geq }, sum);
        parser!(equal, match { EqEq => Eq, BangEq => NotEq }, ordering);
        parser!(and, match { And => And }, equal);
        parser!(or, match { Or => Or }, and);
        or(self)
    }

    fn expr(&mut self) -> Option<SpannedExpr> {
        self.binary_or_unary_or_index_or_member_or_atom()
    }
}

/// Assumes that the input does not contain comments.
fn filter_newlines(tokens: &mut Vec<SpannedToken>) {
    use Token::*;

    let mut dst = 0;
    let mut maybe_prev = None; // The previous retained token, if any.
    for src in 0..tokens.len() {
        let (token, _) = &tokens[src];
        debug_assert!(!matches!(token, Comment(_)));
        if *token != Token::Newline {
            tokens[dst] = tokens[src];
            maybe_prev = Some(&tokens[src].0);
            dst += 1;
            continue;
        }
        if let Some(prev) = maybe_prev
            && matches!(
                prev,
                RBrace
                    | RParen
                    | RBracket
                    | Return
                    | Continue
                    | Break
                    | Ident(_)
                    | Int(_)
                    | Bool(_)
                    | String(_)
                    | StringEnd(_)
                    | Char(_)
            )
            && !tokens.get(src + 1).is_some_and(|(token, _)| {
                token.is_operator() || matches!(token, RParen | RBracket | RBrace)
            })
        {
            tokens[dst] = tokens[src];
            maybe_prev = Some(&tokens[src].0);
            dst += 1;
            continue;
        }
    }
    tokens.truncate(dst);
}
