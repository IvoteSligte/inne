use super::*;

use indentify::*;
use utils::write_comma_separated;

/// Wrapper for implementing [std::fmt::Display] for a type that can otherwise not implement it.
pub(crate) struct Display<T>(pub(crate) T);

// It would be easy to call Display on Type by accident in a type-checking error message
// if it was implemented directly, so we use a wrapper to prevent that.
impl std::fmt::Display for Display<&Type> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match &self.0 {
            Type::Nothing => "nothing",
            Type::Int => "int",
            Type::Bool => "bool",
            Type::Char => "char",
            Type::Range => "range",
            Type::List(element) if **element == Type::Char => "string",
            Type::List(element) => return write!(f, "list<{}>", Display(element.as_ref())),
            Type::Map { key, value } => {
                return write!(
                    f,
                    "map<{}, {}>",
                    Display(key.as_ref()),
                    Display(value.as_ref())
                );
            }
            Type::Named { id, generics } => {
                write!(f, "${id}")?;
                if !generics.is_empty() {
                    f.write_str("<")?;
                    write_comma_separated(f, generics.iter().map(Display))?;
                    f.write_str(">")?;
                }
                return Ok(());
            }
            Type::Generic(id) => return write!(f, "#{id}"),
            Type::UnknownGeneric => "?",
            Type::CValue => "c_value",
            Type::CType => "c_type",
            Type::Dll => "dll",
            Type::DllFunc => "dll_func",
        })
    }
}

impl std::fmt::Display for Hir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // NOTE: Not sure why it doesn't work without the dyn conversion.
        let f: &mut dyn std::fmt::Write = &mut IndentWriter::new("    ", f);
        writeln!(f, "HIR:")?;
        for Func {
            id,
            source_id: _,
            name: (name, _),
            generics,
            params,
            return_type,
            num_locals: _,
            body,
        } in &self.funcs
        {
            write!(f, "func _{} {name}", id)?;
            if !generics.is_empty() {
                f.write_str("<")?;
                for (i, generic) in generics.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{}", generic.0)?;
                }
                f.write_str(">")?;
            }
            f.write_str("(")?;
            for (i, param) in params.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write!(
                    f,
                    "_{} {}: {}",
                    param.var_id,
                    param.name.0,
                    Display(&param.r#type.0)
                )?;
            }
            write!(f, ") ")?;
            if let Some((return_type, _)) = return_type {
                write!(f, "-> {}", Display(return_type))?;
            }
            match body {
                FuncBody::Normal(stmts) => {
                    writeln!(f, " {{{INDENT}")?;
                    for stmt in stmts {
                        writeln!(f, "{stmt}")?;
                    }
                    writeln!(f, "{DEDENT}}}")?;
                }
                FuncBody::Compiled(_) => f.write_str(";")?,
            }
        }
        Ok(())
    }
}

impl std::fmt::Display for Stmt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stmt::VarDef(VarDef {
                id,
                name: (name, _),
                value: (value, _),
            }) => {
                write!(f, "var _{id} {name} = {value};")
            }
            Stmt::Expr((expr, _)) => write!(f, "{expr};"),
            Stmt::Assign(Assign {
                op: (op, _),
                target: (target, _),
                value: (value, _),
            }) => {
                write!(f, "{target} {op} {value};")
            }
            Stmt::If(If { choices, r#else }) => {
                writeln!(f, "if {} ", choices[0].cond.0)?;
                write_block(&choices[0].then, f)?;
                for Choice { cond, then } in &choices[1..] {
                    write!(f, " else if {} ", cond.0)?;
                    write_block(then, f)?;
                }
                if let Some(r#else) = r#else {
                    write!(f, " else ")?;
                    write_block(r#else, f)?;
                }
                Ok(())
            }
            Stmt::Match(Match { expr, arms }) => {
                writeln!(f, "match {} {{{INDENT}", expr.0)?;
                for MatchArm { pattern, body } in arms {
                    write!(f, "{} ", pattern)?;
                    write_block(body, f)?;
                }
                write!(f, "{DEDENT}}}")
            }
            Stmt::For(For {
                var_id,
                var: (var, _),
                iter: (iter, _),
                body,
            }) => {
                write!(f, "for _{var_id} {var} in {iter} ")?;
                write_block(body, f)
            }
            Stmt::While(While {
                cond: (cond, _),
                body,
            }) => {
                write!(f, "while {cond} ")?;
                write_block(body, f)
            }
            Stmt::Loop(Loop { body }) => {
                write!(f, "loop ")?;
                write_block(body, f)
            }
            Stmt::Break(_) => write!(f, "break;"),
            Stmt::Continue(_) => write!(f, "continue;"),
            Stmt::Return((value, _)) => {
                f.write_str("return")?;
                if let Some((value, _)) = value {
                    write!(f, " {value}")?;
                }
                f.write_str(";")
            }
        }
    }
}

impl std::fmt::Display for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Expr::Binary(Binary { op, left, right }) => {
                write!(f, "({} {} {})", left.0, op.0, right.0)
            }
            Expr::Unary(Unary { op, expr }) => write!(f, "({}{})", op.0, expr.0),
            Expr::Call(Call { name, args, .. }) => {
                write!(f, "{}(", name.0)?;
                write_comma_separated(f, args.iter().map(|(arg, _)| arg))?;
                f.write_str(")")
            }
            Expr::EmptyList(EmptyList { element_type }) => {
                f.write_str("[<")?;
                Display(&element_type.0).fmt(f)?;
                f.write_str(">]")
            }
            Expr::List(List { elements }) => {
                f.write_str("[")?;
                write_comma_separated(f, elements.iter().map(|(elem, _)| elem))?;
                f.write_str("]")
            }
            Expr::EmptyMap(EmptyMap {
                key_type,
                value_type,
            }) => {
                f.write_str("{<")?;
                Display(&key_type.0).fmt(f)?;
                f.write_str(", ")?;
                Display(&value_type.0).fmt(f)?;
                f.write_str(">}")
            }
            Expr::Map(Map { pairs }) => {
                f.write_str("{")?;
                write_comma_separated(f, pairs.iter())?;
                f.write_str("}")
            }
            Expr::Index(Index { collection, index }) => {
                f.write_str("(")?;
                collection.0.fmt(f)?;
                f.write_str("[")?;
                index.0.fmt(f)?;
                f.write_str("]")?;
                f.write_str(")")
            }
            Expr::Range(Range { start, end }) => write!(f, "{}..{}", start.0, end.0),
            Expr::Var(Var {
                id,
                is_ref_param: _,
            }) => write!(f, "_{id}"),
            Expr::Global(id) => write!(f, "g_{id}"),
            Expr::Int(int) => write!(f, "{int}"),
            Expr::Bool(bool) => write!(f, "{bool}"),
            Expr::String(string) => write!(f, "{string:?}"),
            Expr::Char(char) => write!(f, "{char:?}"),
            Expr::EnumStructLiteral(EnumStructLiteral {
                type_id,
                name,
                variant,
                fields,
            }) => {
                write!(f, "(type {type_id} {})", name.0)?;
                if let Some(variant) = variant {
                    write!(f, ":{}", variant.name.0)?;
                    if let Some(payload) = &variant.payload {
                        write!(f, "({})", payload.0)?;
                    }
                }
                f.write_str(":{")?;
                write_comma_separated(f, fields.iter())?;
                f.write_str("}")
            }

            Expr::Member(Member { expr, member, .. }) => {
                write!(f, "({}).{}", expr.0, member.0)
            }
            Expr::FormatString(FormatString { segments, end_text }) => {
                f.write_str("\"")?;
                for (text, expr) in segments {
                    text.0
                        .with_original(|original| write!(f, "{}{{{}}}", original, expr.0))?;
                }
                end_text.0.with_original(|original| f.write_str(original))?;
                f.write_str("\"")
            }
            Expr::Builtin(builtin) => match builtin {
                Builtin::Print {
                    args,
                    newline: true,
                } => write_call(f, "print", args),
                Builtin::Print {
                    args,
                    newline: false,
                } => write_call(f, "print_no_line", args),
                Builtin::Len { collection } => write_call(f, "len", [&**collection]),
                Builtin::Contains { collection, key } => {
                    write_call(f, "contains", [&**collection, &**key])
                }
                Builtin::Push { list, value } => write_call(f, "push", [&**list, &**value]),
                Builtin::Insert { map, key, value } => {
                    write_call(f, "insert", [&**map, &**key, &**value])
                }
                Builtin::RemoveAt { list, index } => {
                    write_call(f, "remove_at", [&**list, &**index])
                }
                Builtin::ProjectDir => f.write_str("PROJECT_DIR"),
                Builtin::Nothing => f.write_str("NOTHING"),
                Builtin::ToChar(value) => write!(f, "to_char({})", value.0),
                Builtin::ToInt(value) => write!(f, "to_int({})", value.0),
                Builtin::CType(c_type) => write!(f, "c_type:{c_type}"),
                Builtin::CStructType { fields } => write!(f, "c_type:_struct({})", fields.0),
                Builtin::ToC { value, c_type } => write!(f, "to_c({}, {c_type})", value.0),
                Builtin::FromC { value, c_type } => write!(f, "from_c({}, {c_type})", value.0),
                Builtin::CGetField { value, field_index } => {
                    write!(f, "c_get_field({}, {})", value.0, field_index.0)
                }
                Builtin::DllOpen { path } => write!(f, "dll_open({})", path.0),
                Builtin::DllGetFunc {
                    dll,
                    name,
                    arg_types,
                    return_type,
                } => {
                    write!(
                        f,
                        "dll_get_func({}, {}, {}, {})",
                        dll.0, name.0, arg_types.0, return_type.0
                    )
                }
                Builtin::DllCall { dll_func, arg_list } => {
                    write!(f, "dll_call({}, {})", dll_func.0, arg_list.0)
                }
            },
            Expr::Unknown => f.write_str("<unknown>"),
        }
    }
}

fn write_call<'a>(
    f: &mut std::fmt::Formatter<'_>,
    name: &str,
    args: impl IntoIterator<Item = &'a SpannedExpr>,
) -> std::fmt::Result {
    utils::write_function_call(f, name, args.into_iter().map(|(arg, _)| arg))
}

impl std::fmt::Display for Pair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.key.0.fmt(f)?;
        f.write_str(": ")?;
        self.value.0.fmt(f)
    }
}

impl std::fmt::Display for FieldLiteral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.0.fmt(f)?;
        f.write_str(": ")?;
        self.value.0.fmt(f)
    }
}

impl std::fmt::Display for Pattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pattern::Variant {
                variant_index: _,
                name,
                payload,
            } => {
                name.0.fmt(f)?;
                if let Some(payload_name) = payload {
                    f.write_str("(")?;
                    payload_name.0.fmt(f)?;
                    f.write_str(")")?;
                }
                Ok(())
            }
        }
    }
}

// Cannot implement `std::fmt::Display` for `Block` since it is a type alias of `Vec<Stmt>`.
fn write_block(block: &Block, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    writeln!(f, "{{{INDENT}")?;
    for stmt in block {
        writeln!(f, "{stmt}")?;
    }
    write!(f, "{DEDENT}}}")
}
