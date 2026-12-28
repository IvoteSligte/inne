use super::*;

pub fn on_stmt(stmt: &mut Stmt, f_stmt: &impl Fn(&mut Stmt), f_expr: &impl Fn(&mut Spanned<Expr>)) {
    let on_stmts = |stmts: &mut [Stmt]| {
        stmts
            .iter_mut()
            .for_each(|stmt| on_stmt(stmt, f_stmt, f_expr))
    };
    f_stmt(stmt);
    match stmt {
        Stmt::VarDef(var_def) => f_expr(&mut var_def.value),
        Stmt::Expr(expr) => f_expr(expr),
        Stmt::Assign(assign) => {
            f_expr(&mut assign.target);
            f_expr(&mut assign.value);
        }
        Stmt::If(r#if) => {
            r#if.choices.iter_mut().for_each(|choice| {
                f_expr(&mut choice.cond);
                on_stmts(&mut choice.then);
            });
            if let Some(r#else) = &mut r#if.r#else {
                on_stmts(r#else);
            }
        }
        Stmt::Match(r#match) => {
            f_expr(&mut r#match.expr);
            r#match
                .arms
                .iter_mut()
                .for_each(|arm| on_stmts(&mut arm.body));
        }
        Stmt::For(r#for) => {
            f_expr(&mut r#for.iter);
            on_stmts(&mut r#for.body);
        }
        Stmt::While(r#while) => {
            f_expr(&mut r#while.cond);
            on_stmts(&mut r#while.body);
        }
        Stmt::Loop(r#loop) => on_stmts(&mut r#loop.body),
        Stmt::Break(_) | Stmt::Continue(_) | Stmt::Return(_) => {}
    }
}

pub fn on_expr(expr: &mut Spanned<Expr>, f: &impl Fn(&mut Spanned<Expr>)) {
    macro_rules! on_expr {
        ($($expr:expr),*$(,)?) => {{
            $(on_expr(&mut $expr, f));*
        }};
        (each $list:expr) => {
            $list.iter_mut().for_each(|expr| on_expr(expr, f))
        };
    }
    f(expr);
    use crate::hir::Builtin;
    use Expr::*;
    match &mut expr.0 {
        Binary(binary) => {
            on_expr!(binary.left, binary.right);
        }
        Unary(unary) => on_expr!(unary.expr),
        Call(call) => on_expr!(each call.args),
        List(list) => on_expr!(each list.elements),
        Map(map) => map
            .pairs
            .iter_mut()
            .for_each(|pair| on_expr!(pair.key, pair.value)),
        EnumStructLiteral(type_literal) => {
            type_literal
                .fields
                .iter_mut()
                .for_each(|field| on_expr!(&mut field.value));
            if let Some(payload) = &mut type_literal
                .variant
                .as_mut()
                .and_then(|variant| variant.payload.as_deref_mut())
            {
                on_expr!(*payload)
            }
        }
        Index(index) => on_expr!(index.expr, index.index),
        Member(member) => on_expr!(member.expr),
        Range(range) => on_expr!(range.start, range.end),
        FormatString(format_string) => format_string
            .segments
            .iter_mut()
            .for_each(|(_, expr)| on_expr!(*expr)),
        Int(_) | Bool(_) | Char(_) | String(_) | Var(_) | Global(_) | EmptyList(_)
        | EmptyMap(_) | Unknown => {}
        VarRef(_) | Deref(_) | Copy(_) => unreachable!(),
        Builtin(builtin) => match builtin {
            Builtin::Print { args } => on_expr!(each args),
            Builtin::Len { collection } => on_expr!(*collection),
            Builtin::Contains { collection, key } => on_expr!(*collection, *key),
            Builtin::Push { list, value } => on_expr!(*list, *value),
            Builtin::RemoveAt { list, index } => on_expr!(*list, *index),
            Builtin::ToC { value, c_type: _ } => on_expr!(*value),
            Builtin::FromC { value, c_type: _ } => on_expr!(*value),
            Builtin::CGetField { value, field_index } => on_expr!(*value, *field_index),
            Builtin::CGetPtr { value } => on_expr!(*value),
            Builtin::ToChar(value) | Builtin::ToInt(value) => on_expr!(*value),
            Builtin::CType(_) | Builtin::ProjectDir | Builtin::Nothing => {}
            Builtin::CStructType { fields } => on_expr!(*fields),
            Builtin::DllOpen { path } => on_expr!(*path),
            Builtin::DllGetFunc {
                dll,
                name,
                arg_types,
                return_type,
            } => on_expr!(*dll, *name, *arg_types, *return_type),
            Builtin::DllCall { dll_func, arg_list } => on_expr!(*dll_func, *arg_list),
        },
    }
}
