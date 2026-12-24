use inne::{Span, Spanned, hir::*, parser::SpannedToken};

// TODO: also identify IDs in imports, which do not occur in HIR,
//       but can be matched using the spans in hir.globals and such.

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
        global_find(hir.main_func_id, global, &mut |span, id, is_def| {
            ids.push((span, id, is_def))
        })
    });
    hir.types.iter().for_each(|r#type| {
        type_def_find(r#type, &mut |span, id, is_def| ids.push((span, id, is_def)))
    });
    ids
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Id {
    /// Tuple of `(FuncId, VarId)` so that the ID is globally unique. `VarId` alone is not.
    Var((FuncId, VarId)),
    Global(GlobalId),
    Func(FuncId),
    TypeDef(TypeId),
    Field(usize),   // TODO: add TypeId to make globally unique
    Variant(usize), // TODO: add TypeId to make globally unique
    Generic(usize), // TODO: add FuncId/TypeId to make globally unique
    Nothing,
    Int,
    Bool,
    Char,
    String,
    UnknownGeneric,
    CValue,
    CType,
    Dll,
    DllFunc,
    Ref,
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
            f(name.1, Id::Var((func.id, *var_id)), true);
            type_find(r#type, f);
        },
    );
    return_type.as_ref().inspect(|r#type| type_find(r#type, f));
    match body {
        FuncBody::Normal(stmts) => stmts_find(func.id, stmts, f),
        FuncBody::Compiled(_) => {}
    }
}

pub fn global_find(main_func_id: FuncId, global: &Global, f: &mut impl FnMut(Span, Id, bool)) {
    let Global {
        id,
        source_id: _,
        name,
        value,
        r#type: _, // Inferred, not in source-code, so not relevant for the search
    } = global;
    f(name.1, Id::Global(*id), true);
    match value {
        GlobalValue::Normal(value) => expr_find(main_func_id, value, f),
        GlobalValue::Compiled => {}
    }
}

pub fn type_def_find(type_def: &TypeDef, f: &mut impl FnMut(Span, Id, bool)) {
    let TypeDef {
        id,
        source_id: _,
        name,
        generics,
        variants,
        fields,
    } = type_def;
    f(name.1, Id::TypeDef(*id), true);
    generics_find(generics, f);
    fields
        .iter()
        .enumerate()
        .for_each(|(index, Field { name, r#type })| {
            f(name.1, Id::Field(index), true);
            type_find(r#type, f);
        });
    variants
        .iter()
        .enumerate()
        .for_each(|(index, Variant { name, payload })| {
            f(name.1, Id::Variant(index), true);
            payload.as_ref().inspect(|payload| type_find(payload, f));
        });
}

// TODO: accurately determine and match list element, map key/value and named type generic spans

pub fn type_find((r#type, span): &Spanned<Type>, f: &mut impl FnMut(Span, Id, bool)) {
    let span = *span;
    match r#type {
        Type::Nothing => f(span, Id::Nothing, false),
        Type::Int => f(span, Id::Int, false),
        Type::Bool => f(span, Id::Bool, false),
        Type::Char => f(span, Id::Char, false),
        Type::UnknownGeneric => f(span, Id::UnknownGeneric, false),
        Type::CValue => f(span, Id::CValue, false),
        Type::CType => f(span, Id::CType, false),
        Type::Ref(_) => {
            let span = Span::new(span.start, span.start + 3, span.source_id);
            f(span, Id::Ref, false);
            // The span of the referenced type cannot be determined.
        }
        Type::Range => unreachable!(),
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
        Type::Dll => f(span, Id::Dll, false),
        Type::DllFunc => f(span, Id::DllFunc, false),
    }
}

/// Takes a list of generics definitions.
pub fn generics_find(generics: &[Name], f: &mut impl FnMut(Span, Id, bool)) {
    generics
        .iter()
        .enumerate()
        .for_each(|(index, generic)| f(generic.1, Id::Generic(index), true))
}

pub fn stmts_find(func_id: FuncId, stmts: &[Stmt], f: &mut impl FnMut(Span, Id, bool)) {
    stmts.iter().for_each(|stmt| stmt_find(func_id, stmt, f))
}

pub fn stmt_find(func_id: FuncId, stmt: &Stmt, f: &mut impl FnMut(Span, Id, bool)) {
    macro_rules! expr_find {
        ($expr:expr) => {
            expr_find(func_id, $expr, f)
        };
    }
    macro_rules! stmts_find {
        ($stmts:expr) => {
            stmts_find(func_id, $stmts, f)
        };
    }
    match stmt {
        Stmt::VarDef(var_def) => {
            f(var_def.name.1, Id::Var((func_id, var_def.id)), true);
            expr_find!(&var_def.value)
        }
        Stmt::Expr(expr) => expr_find!(expr),
        Stmt::Assign(Assign {
            op: _,
            target: assign_target,
            value,
        }) => {
            expr_find!(assign_target);
            expr_find!(value)
        }
        Stmt::If(If { choices, r#else }) => {
            choices.iter().for_each(|choice| {
                expr_find!(&choice.cond);
                stmts_find!(&choice.then);
            });
            r#else.as_ref().inspect(|r#else| stmts_find!(r#else));
        }
        Stmt::Match(Match { expr, arms }) => {
            expr_find!(expr);
            arms.iter().for_each(|arm| {
                pattern_find(&arm.pattern, f);
                stmts_find!(&arm.body);
            })
        }
        Stmt::For(For {
            var_id,
            var,
            iter,
            body,
        }) => {
            f(var.1, Id::Var((func_id, *var_id)), true);
            expr_find!(iter);
            stmts_find!(&body);
        }
        Stmt::While(While { cond, body }) => {
            expr_find!(cond);
            stmts_find!(body);
        }
        Stmt::Loop(Loop { body }) => stmts_find!(body),
        Stmt::Break(_) | Stmt::Continue(_) => {}
        Stmt::Return((expr, _)) => {
            expr.as_ref().inspect(|expr| expr_find!(expr));
        }
    }
}

pub fn expr_find(func_id: FuncId, (expr, span): &SpannedExpr, f: &mut impl FnMut(Span, Id, bool)) {
    expr_find_inner(func_id, (expr, *span), f)
}

pub fn expr_find_inner(
    func_id: FuncId,
    (expr, span): Spanned<&Expr>,
    f: &mut impl FnMut(Span, Id, bool),
) {
    macro_rules! expr_find {
        ($expr:expr) => {
            expr_find(func_id, $expr, f)
        };
    }
    match expr {
        Expr::Binary(Binary { op: _, left, right }) => {
            expr_find!(left);
            expr_find!(right);
        }
        Expr::Unary(Unary { op: _, expr }) => expr_find!(expr),
        Expr::Call(Call {
            name,
            func_id,
            args,
        }) => {
            f(name.1, Id::Func(*func_id), false);
            args.iter().for_each(|arg| expr_find!(arg));
        }
        Expr::EmptyList(EmptyList { element_type }) => type_find(element_type, f),
        Expr::List(List { elements }) => elements.iter().for_each(|element| expr_find!(element)),
        Expr::EmptyMap(EmptyMap {
            key_type,
            value_type,
        }) => {
            type_find(key_type, f);
            type_find(value_type, f);
        }
        Expr::Map(Map { pairs }) => pairs.iter().for_each(|Pair { key, value }| {
            expr_find!(key);
            expr_find!(value);
        }),
        Expr::TypeLiteral(TypeLiteral {
            type_id,
            name,
            variant,
            fields,
        }) => {
            f(name.1, Id::TypeDef(*type_id), false);
            fields
                .iter()
                .enumerate()
                .for_each(|(index, FieldLiteral { name, value })| {
                    f(name.1, Id::Field(index), false);
                    expr_find!(value);
                });
            if let Some(variant) = variant {
                f(name.1, Id::Variant(variant.index), false);
                variant
                    .payload
                    .as_ref()
                    .inspect(|payload| expr_find!(payload));
            }
        }
        Expr::Index(Index { expr, index }) => {
            expr_find!(expr);
            expr_find!(index)
        }
        Expr::Member(Member {
            type_id: _,     // Unresolved in HIR
            field_index: _, // Unresolved in HIR
            expr,
            member,
        }) => {
            expr_find!(expr);
            f(member.1, Id::Unresolved, false)
        }
        Expr::Range(Range { start, end }) => {
            expr_find!(start);
            expr_find!(end)
        }
        Expr::Var(id) => f(span, Id::Var((func_id, *id)), false),
        Expr::Global(id) => f(span, Id::Global(*id), false),
        Expr::VarRef(id) => f(span, Id::Var((func_id, *id)), false),
        Expr::Int(_) | Expr::Bool(_) | Expr::Char(_) | Expr::String(_) => {}
        Expr::FormatString(FormatString {
            segments,
            end_text: _,
        }) => segments.iter().for_each(|(_, expr)| expr_find!(expr)),
        Expr::Deref(expr) => expr_find_inner(func_id, (expr, span), f),
        Expr::Copy(expr) => expr_find_inner(func_id, (expr, span), f),
        Expr::Builtin(builtin) => match builtin {
            // TODO: call f with Id::Print and other builtins
            Builtin::Print { args } => args.iter().for_each(|expr| expr_find!(expr)),
            Builtin::Len { collection } => expr_find!(collection),
            Builtin::Contains { collection, key } => {
                expr_find!(collection);
                expr_find!(key)
            }
            Builtin::Push { list, value } => {
                expr_find!(list);
                expr_find!(value)
            }
            Builtin::RemoveAt { list, index } => {
                expr_find!(list);
                expr_find!(index)
            }
            Builtin::ProjectDir | Builtin::CType(_) => {}
            Builtin::ToC { value, c_type: _ } => expr_find!(value),
            Builtin::FromC { value, c_type: _ } => expr_find!(value),
            Builtin::DllOpen { path } => expr_find!(path),
            Builtin::DllGetFunc {
                dll,
                name,
                arg_types,
                return_type,
            } => {
                expr_find!(dll);
                expr_find!(name);
                expr_find!(arg_types);
                expr_find!(return_type)
            }
            Builtin::DllCall { dll_func, arg_list } => {
                expr_find!(dll_func);
                expr_find!(arg_list)
            }
        },
        Expr::Unknown => {}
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
