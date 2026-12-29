use super::*;

use utils::write_comma_separated;

pub(super) struct Display<'hir, T> {
    pub types: &'hir [EnumStruct],
    pub generic_names: &'hir [(SymbolId, Span)],
    pub value: T,
}

impl<T> Display<'_, T> {
    fn with(&self, value: T) -> Self {
        Self { value, ..*self }
    }
}

impl std::fmt::Display for Display<'_, &'_ Type> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            types,
            generic_names,
            value: r#type,
        } = self;
        match r#type {
            Type::Nothing
            | Type::Int
            | Type::Bool
            | Type::Char
            | Type::Range
            | Type::CValue
            | Type::CType
            | Type::Dll
            | Type::DllFunc => hir::Display(*r#type).fmt(f),
            Type::Ref(value) => write!(f, "ref {}", self.with(value)),
            Type::List(element) => {
                if **element == Type::Char {
                    f.write_str("string")
                } else {
                    write!(f, "list<{}>", self.with(element))
                }
            }
            Type::Map { key, value } => {
                write!(f, "map<{}, {}>", self.with(key), self.with(value))
            }
            Type::Named { id, generics } => {
                if *id == TypeId::UNKNOWN {
                    f.write_str("unknown")?;
                } else {
                    write!(f, "{}", types[id.get()].name.0)?;
                }
                if !generics.is_empty() {
                    f.write_str("<")?;
                    write_comma_separated(f, generics.iter().map(|generic| self.with(generic)))?;
                    f.write_str(">")?;
                }
                Ok(())
            }
            Type::Generic(generic_id) => {
                let name = generic_names[generic_id.get()];
                write!(f, "{}", name.0)
            }
            Type::UnknownGeneric => f.write_str("?"),
        }
    }
}
