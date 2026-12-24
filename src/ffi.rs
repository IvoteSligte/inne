use crate::hir;

macro_rules! def_c_type {
    { $($name:ident = $string:literal),*$(,)? } => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum CType {
            $($name),*
        }

        impl std::fmt::Display for CType {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self {
                    $(Self::$name => $string),*
                })
            }
        }

        impl TryFrom<&str> for CType {
            type Error = ();

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                match value {
                    $($string => Ok(Self::$name),)*
                    _ => Err(())
                }
            }
        }
    }
}

def_c_type! {
    Char = "char",
    Int = "int",
    Uint = "uint",
    SizeT = "size_t",
    Int32T = "int32_t",
    Uint32T = "uint32_t",
    Int64T = "int64_t",
    Uint64T = "uint64_t",
}

impl CType {
    pub fn to_inne_type(self) -> hir::Type {
        match self {
            CType::Char => hir::Type::Char,
            CType::Int
            | CType::Uint
            | CType::SizeT
            | CType::Int32T
            | CType::Uint32T
            | CType::Int64T
            | CType::Uint64T => hir::Type::Int,
        }
    }

    pub const fn is_signed(&self) -> bool {
        matches!(
            self,
            CType::Char | CType::Int | CType::Int32T | CType::Int64T
        )
    }
}
