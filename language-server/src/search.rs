use inne::{Span, Spanned, hir::*, parser::SpannedToken};

pub fn tokens_find(tokens: &[SpannedToken], offset: usize) -> Option<SpannedToken> {
    for token @ (_, span) in tokens {
        if span.contains(offset) {
            return Some(*token);
        }
    }
    None
}

/// Returns a list of identifiers with their span, kind, and whether it is a definition or instance.
pub fn extract_idents(hir: &Hir) -> Vec<(Span, Id, bool)> {
    let mut ids = Vec::new();
    hir.funcs
        .iter()
        .for_each(|func| func_find(func, &mut |span, id, is_def| ids.push((span, id, is_def))));
    hir.globals.iter().for_each(|global| {
        global_find(global, &mut |span, id, is_def| ids.push((span, id, is_def)))
    });
    hir.types.iter().for_each(|r#type| {
        type_def_find(r#type, &mut |span, id, is_def| ids.push((span, id, is_def)))
    });
    ids
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Id {
    Var(VarId),
    Global(GlobalId),
    Func(FuncId),
    TypeDef(TypeId),
    Field(usize),
    Variant(usize),
    Generic(usize),
    Nothing,
    Int,
    Bool,
    Char,
    String,
    UnknownGeneric,
    /// Used for variants and members, since those symbols are only resolved during type checking.
    Unresolved,
}

pub fn func_find(func: &Func, f: &mut impl FnMut(Span, Id, bool)) {
    let Func {
        id,
        source_id: _,
        name,
        generics,
        params,
        return_type,
        body,
        num_locals: _,
    } = func;
    f(name.1, Id::Func(*id), true);
    generics_find(generics, f);
    params.iter().for_each(
        |Param {
             var_id,
             name,
             r#type,
         }| {
            f(name.1, Id::Var(*var_id), true);
            type_find(r#type, f);
        },
    );
    return_type.as_ref().inspect(|r#type| type_find(r#type, f));
    match body {
        FuncBody::Normal(stmts) => stmts_find(stmts, f),
        FuncBody::Compiled(_) => {}
    }
}

pub fn global_find(global: &Global, f: &mut impl FnMut(Span, Id, bool)) {
    let Global {
        id,
        source_id: _,
        name,
        value,
        r#type: _, // Inferred, not in source-code, so not relevant for the search
    } = global;
    f(name.1, Id::Global(*id), true);
    match value {
        GlobalValue::Normal(value) => expr_find(value, f),
        GlobalValue::Compiled => {}
    }
}

pub fn type_def_find(type_def: &TypeDef, f: &mut impl FnMut(Span, Id, bool)) {
    match type_def {
        TypeDef::Struct(Struct {
            id,
            source_id: _,
            name,
            generics,
            fields,
        }) => {
            f(name.1, Id::TypeDef(*id), true);
            generics_find(generics, f);
            fields
                .iter()
                .enumerate()
                .for_each(|(index, Field { name, r#type })| {
                    f(name.1, Id::Field(index), true);
                    type_find(r#type, f);
                });
        }
        TypeDef::Enum(Enum {
            id,
            source_id: _,
            name,
            generics,
            variants,
        }) => {
            f(name.1, Id::TypeDef(*id), true);
            generics_find(generics, f);
            variants
                .iter()
                .enumerate()
                .for_each(|(index, Variant { name, payload })| {
                    f(name.1, Id::Variant(index), true);
                    payload.as_ref().inspect(|payload| type_find(payload, f));
                });
        }
    }
}

pub fn type_find((r#type, span): &Spanned<Type>, f: &mut impl FnMut(Span, Id, bool)) {
    type_find_inner((r#type, *span), f)
}

// TODO: accurately determine and match list element, map key/value and named type generic spans
pub fn type_find_inner((r#type, span): Spanned<&Type>, f: &mut impl FnMut(Span, Id, bool)) {
    match r#type {
        Type::Nothing => f(span, Id::Nothing, false),
        Type::Int => f(span, Id::Int, false),
        Type::Bool => f(span, Id::Bool, false),
        Type::Char => f(span, Id::Char, false),
        Type::UnknownGeneric => f(span, Id::UnknownGeneric, false),
        Type::Range | Type::Ref(_) => unreachable!(),
        Type::List(_) => {
            // The component spans cannot be determined.
        }
        Type::Map { key: _, value: _ } => {
            // The component spans cannot be determined.
        }
        Type::Named { id, generics } => {
            if generics.is_empty() {
                f(span, Id::TypeDef(*id), false)
            }
            // The spans of generics cannot be determined.
        }
        Type::Generic(generic_id) => f(span, Id::Generic(generic_id.get()), false),
    }
}

/// Takes a list of generics definitions.
pub fn generics_find(generics: &[Name], f: &mut impl FnMut(Span, Id, bool)) {
    generics
        .iter()
        .enumerate()
        .for_each(|(index, generic)| f(generic.1, Id::Generic(index), true))
}

pub fn stmts_find(stmts: &[Stmt], f: &mut impl FnMut(Span, Id, bool)) {
    stmts.iter().for_each(|stmt| stmt_find(stmt, f))
}

pub fn stmt_find(stmt: &Stmt, f: &mut impl FnMut(Span, Id, bool)) {
    match stmt {
        Stmt::VarDef(var_decl) => f(var_decl.name.1, Id::Var(var_decl.id), true),
        Stmt::Expr(expr) => expr_find(expr, f),
        Stmt::Assign(Assign {
            op: _,
            target: assign_target,
            value,
        }) => {
            expr_find(assign_target, f);
            expr_find(value, f)
        }
        Stmt::If(If { choices, r#else }) => {
            choices.iter().for_each(|choice| {
                expr_find(&choice.cond, f);
                stmts_find(&choice.then, f);
            });
            r#else.as_ref().inspect(|r#else| stmts_find(r#else, f));
        }
        Stmt::Match(Match { expr, arms }) => {
            expr_find(expr, f);
            arms.iter().for_each(|arm| {
                pattern_find(&arm.pattern, f);
                stmts_find(&arm.body, f);
            })
        }
        Stmt::For(For {
            var_id,
            var,
            iter,
            body,
        }) => {
            f(var.1, Id::Var(*var_id), true);
            expr_find(iter, f);
            stmts_find(&body, f);
        }
        Stmt::While(While { cond, body }) => {
            expr_find(cond, f);
            stmts_find(body, f);
        }
        Stmt::Loop(Loop { body }) => stmts_find(body, f),
        Stmt::Break(_) | Stmt::Continue(_) => {}
        Stmt::Return((expr, _)) => {
            expr.as_ref().inspect(|expr| expr_find(expr, f));
        }
    }
}

pub fn expr_find((expr, span): &SpannedExpr, f: &mut impl FnMut(Span, Id, bool)) {
    expr_find_inner((expr, *span), f)
}

pub fn expr_find_inner((expr, span): Spanned<&Expr>, f: &mut impl FnMut(Span, Id, bool)) {
    match expr {
        Expr::Binary(Binary { op: _, left, right }) => {
            expr_find(left, f);
            expr_find(right, f);
        }
        Expr::Unary(Unary { op: _, expr }) => expr_find(expr, f),
        Expr::Call(Call {
            name,
            func_id,
            args,
        }) => {
            f(name.1, Id::Func(*func_id), false);
            args.iter().for_each(|arg| expr_find(arg, f));
        }
        Expr::EmptyList(EmptyList { element_type }) => type_find(element_type, f),
        Expr::List(List { elements }) => elements.iter().for_each(|element| expr_find(element, f)),
        Expr::EmptyMap(EmptyMap {
            key_type,
            value_type,
        }) => {
            type_find(key_type, f);
            type_find(value_type, f);
        }
        Expr::Map(Map { pairs }) => pairs.iter().for_each(|Pair { key, value }| {
            expr_find(key, f);
            expr_find(value, f);
        }),
        Expr::StructLiteral(StructLiteral {
            type_id,
            name,
            fields,
        }) => {
            f(name.1, Id::TypeDef(*type_id), false);
            fields
                .iter()
                .enumerate()
                .for_each(|(index, FieldLiteral { name, value })| {
                    f(name.1, Id::Field(index), false);
                    expr_find(value, f);
                });
        }
        Expr::VariantLiteral(VariantLiteral {
            type_id,
            variant_index,
            enum_name,
            name,
            payload,
        }) => {
            f(enum_name.1, Id::TypeDef(*type_id), false);
            f(name.1, Id::Variant(*variant_index), false);
            payload.as_ref().inspect(|payload| expr_find(payload, f));
        }
        Expr::Index(Index { expr, index }) => {
            expr_find(expr, f);
            expr_find(index, f)
        }
        Expr::Member(Member {
            type_id: _,     // Unresolved in HIR
            field_index: _, // Unresolved in HIR
            expr,
            member,
        }) => {
            expr_find(expr, f);
            f(member.1, Id::Unresolved, false)
        }
        Expr::Range(Range { start, end }) => {
            expr_find(start, f);
            expr_find(end, f)
        }
        Expr::Var(id) => f(span, Id::Var(*id), false),
        Expr::Global(id) => f(span, Id::Global(*id), false),
        Expr::VarRef(id) => f(span, Id::Var(*id), false),
        Expr::Int(_) | Expr::Bool(_) | Expr::Char(_) | Expr::String(_) => {}
        Expr::FormatString(FormatString {
            segments,
            end_text: _,
        }) => segments.iter().for_each(|(_, expr)| expr_find(expr, f)),
        Expr::Deref(expr) => expr_find_inner((expr, span), f),
        Expr::Copy(expr) => expr_find_inner((expr, span), f),
    }
}

pub fn pattern_find(pattern: &Pattern, f: &mut impl FnMut(Span, Id, bool)) {
    match pattern {
        Pattern::Variant {
            variant_index: _,
            name,
            payload,
        } => {
            f(name.1, Id::Unresolved, false);
            payload.inspect(|(_, payload)| f(payload.1, Id::Unresolved, true));
        }
    }
}
