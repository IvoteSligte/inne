use super::*;

use indentify::*;
use utils::write_comma_separated;

impl std::fmt::Display for Constant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Constant::Nothing => f.write_str("Nothing"),
            Constant::Int(int) => write!(f, "{int}"),
            Constant::Bool(bool) => write!(f, "{bool}"),
            Constant::Char(char) => write!(f, "{char:?}"),
            Constant::List {
                elements,
                is_string,
            } => {
                if *is_string {
                    f.write_str("\"")?;
                    elements
                        .iter()
                        .map(|value| {
                            let Constant::Char(char) = value else {
                                unreachable!()
                            };
                            write!(f, "{char}")
                        })
                        .collect::<std::fmt::Result>()?;
                    f.write_str("\"")
                } else {
                    f.write_str("[")?;
                    write_comma_separated(f, elements)?;
                    f.write_str("]")
                }
            }
            Constant::Map(pairs) => {
                f.write_str("{")?;
                for (i, pair) in pairs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    pair.0.fmt(f)?;
                    f.write_str(": ")?;
                    pair.1.fmt(f)?;
                }
                f.write_str("}")
            }
            Constant::Range { start, end } => write!(f, "{start}..{end}"),
            Constant::Type {
                type_id,
                variant,
                fields,
            } => {
                write!(f, "_{}", type_id.get())?;
                if let Some(variant) = variant {
                    write!(f, ":{}", variant.index)?;
                    if let Some(payload) = variant.payload.as_ref() {
                        f.write_str("(")?;
                        payload.fmt(f)?;
                        f.write_str(")")?;
                    }
                }
                f.write_str(":{")?;
                for (i, value) in fields.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    value.fmt(f)?;
                }
                f.write_str("}")
            }
            Constant::CType(c_type) => write!(f, "c_type:{c_type}"),
        }
    }
}

impl std::fmt::Display for Mir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // NOTE: Not sure why it doesn't work without the dyn conversion.
        let f: &mut dyn std::fmt::Write = &mut IndentWriter::new("    ", f);
        writeln!(f, "MIR:")?;
        for func in &self.funcs {
            writeln!(f, "{func}\n")?;
        }
        Ok(())
    }
}

impl std::fmt::Display for Func {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            name,
            stack_space,
            blocks,
        } = self;
        // TODO: also print function's module ID
        writeln!(
            f,
            "func {name}({} locals) -> _0 {{{INDENT}",
            stack_space - 1
        )?;
        for (i, block) in blocks.iter().enumerate() {
            writeln!(f, "block {i} {block}")?;
        }
        write!(f, "{DEDENT}}}")?;
        Ok(())
    }
}

impl std::fmt::Display for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { stmts, branch } = self;
        writeln!(f, "{{{INDENT}")?;
        for stmt in stmts {
            writeln!(f, "{stmt}")?;
        }
        writeln!(f, "{branch}")?;
        write!(f, "{DEDENT}}}")?;
        Ok(())
    }
}

pub(crate) fn write_tuple(
    elements: &[LocalId],
    f: &mut std::fmt::Formatter<'_>,
) -> std::fmt::Result {
    write!(f, "(",)?;
    for (i, element) in elements.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "_{}", element)?;
    }
    write!(f, ")")
}

impl std::fmt::Display for Stmt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { local_id, op } = self;
        write!(f, "var _{} = ", local_id)?;
        use Op::*;
        match op {
            Constant(value) => write!(f, "Constant({})", value),
            Call { func_id, args } => {
                write!(f, "Call<func {}>", func_id.get())?;
                write_tuple(args, f)
            }
            List(elements) => {
                f.write_str("List(")?;
                write_comma_separated(f, elements.iter().map(|id| id))?;
                f.write_str(")")
            }
            Map(pairs) => {
                f.write_str("Map(")?;
                for (i, pair) in pairs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "_{}: _{}", pair.key.0, pair.value.0)?;
                }
                f.write_str(")")
            }
            Print { args, newline } => {
                write!(f, "Print")?;
                f.write_str("(")?;
                write_comma_separated(f, args.iter().map(|id| format!("_{id}")))?;
                if !newline {
                    if !args.is_empty() {
                        f.write_str(", ")?;
                    }
                    f.write_str("newline=false")?;
                }
                f.write_str(")")
            }
            Len(local_id) => write!(f, "Len(_{local_id})"),
            Contains {
                collection: map,
                key,
            } => write!(f, "Contains(_{map}, _{key})"),
            Push { list, value } => write!(f, "Push(_{list}, _{value})"),
            Insert { map, key, value } => write!(f, "Insert(_{map}, _{key}, _{value})"),
            RemoveAt { list, index } => write!(f, "RemoveAt(_{list}, _{index})"),
            Format { args } => {
                write!(f, "Format")?;
                write_tuple(args, f)
            }
            Assign { target, value } => {
                write!(f, "Assign(_{target}, _{value})")
            }
            AssignToGlobal { target, value } => write!(f, "AssignToGlobal(g_{target}, _{value})"),
            Add(binary) | Sub(binary) | Mul(binary) | Div(binary) | Mod(binary) | Eq(binary)
            | Neq(binary) | Lt(binary) | Leq(binary) | Gt(binary) | Geq(binary) | And(binary)
            | Or(binary) => {
                let name = match op {
                    Add(_) => "Add",
                    Sub(_) => "Sub",
                    Mul(_) => "Mul",
                    Div(_) => "Div",
                    Mod(_) => "Mod",
                    Eq(_) => "Eq",
                    Neq(_) => "Neq",
                    Lt(_) => "Lt",
                    Leq(_) => "Leq",
                    Gt(_) => "Gt",
                    Geq(_) => "Geq",
                    And(_) => "And",
                    Or(_) => "Or",
                    _ => unreachable!(),
                };
                write!(f, "{}(_{}, _{})", name, binary.left, binary.right)
            }
            Neg(value) => write!(f, "Neg(_{})", value),
            Not(value) => write!(f, "Not(_{})", value),
            Range { start, end } => write!(f, "Range(_{}, _{})", start, end),
            IntoIter(iter) => write!(f, "IntoIter(_{})", iter),
            Next { target, iter } => write!(f, "Next(_{}, _{})", target, iter),
            EnumStruct {
                type_id,
                variant,
                fields,
            } => {
                write!(f, "TypeValue(type {}", type_id)?;
                if let Some(variant) = variant {
                    write!(f, ", variant {}", variant.index)?;
                    if let Some(payload) = &variant.payload {
                        write!(f, ", payload _{}", payload)?;
                    }
                    write!(f, ")")?;
                }
                for field in fields {
                    write!(f, ", field _{}", field)?;
                }
                write!(f, ")")
            }
            PointToLocal(local_id) => write!(f, "PointToLocal(_{local_id})"),
            PointToIndex { collection, index } => {
                write!(f, "PointToIndex(_{collection}, _{index})")
            }
            Copy(local_id) => write!(f, "Copy(_{local_id})"),
            PointToField { expr, field_index } => {
                write!(f, "PointToField(_{expr}, field {field_index})")
            }
            IsVariant {
                expr,
                variant_index,
            } => write!(f, "IsVariant(_{expr}, variant {variant_index})"),
            GetPayload(expr) => write!(f, "GetPayload(_{expr})"),
            Global(id) => write!(f, "g_{id}"),
            ProjectDir { path } => write!(f, "ProjectDir({path:?})"),
            Nothing => f.write_str("Nothing"),
            Drop(id) => write!(f, "Drop(_{id})"),
            DropInPlace(id) => write!(f, "DropInPlace(_{id})"),
            ToChar(id) => write!(f, "ToChar(_{id})"),
            ToInt(id) => write!(f, "ToInt(_{id})"),
            ToC { value, c_type } => write!(f, "ToC(_{value}, {c_type})"),
            FromC { value, c_type } => write!(f, "FromC(_{value}, {c_type})"),
            CGetField { value, field_index } => write!(f, "CGetField(_{value}, _{field_index})"),
            CStructType { fields } => write!(f, "CStructType(_{fields})"),
            DllOpen { path } => write!(f, "OpenDll(_{path})"),
            DllGetFunc {
                dll,
                name,
                arg_types,
                return_type,
            } => write!(
                f,
                "DllGetFunction(_{dll}, _{name}, _{arg_types}, _{return_type})"
            ),
            DllCall { dll_func, arg_list } => write!(f, "DllCall(_{dll_func}, _{arg_list})"),
        }
    }
}

impl std::fmt::Display for Branch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Branch::Jump(target) => write!(f, "Jump(block {})", target),
            Branch::Cond {
                cond,
                true_target,
                false_target,
            } => {
                write!(
                    f,
                    "Cond(_{}, block {}, block {})",
                    cond, true_target, false_target
                )
            }
            Branch::Return => write!(f, "Return"),
        }
    }
}
