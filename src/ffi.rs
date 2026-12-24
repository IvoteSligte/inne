use crate::hir;

use libffi::middle as libffi;

macro_rules! def_c_type {
    { $($name:ident: $type:ty = $string:literal),*$(,)? } => {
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

        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum CValue {
            $($name($type)),*
        }

        impl CValue {
            pub fn to_libffi_arg(&self) -> libffi::Arg<'_> {
                match self {
                    $(Self::$name(value) => libffi::Arg::new(value)),*
                }
            }
        }

        impl std::fmt::Display for CValue {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    $(Self::$name(value) => write!(f, "({}){:?}", $string, value)),*
                }
            }
        }
    }
}

def_c_type! {
    Char: std::ffi::c_char = "char",
    Int: std::ffi::c_int = "int",
    Uint: std::ffi::c_uint = "uint",
    SizeT: usize = "size_t",
    UintPtrT: usize = "uintptr_t",
    Int32T: i32 = "int32_t",
    Uint32T: u32 = "uint32_t",
    Int64T: i64 = "int64_t",
    Uint64T: u64 = "uint64_t",
    Void: () = "void",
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
            | CType::Uint64T
            | CType::UintPtrT => hir::Type::Int,
            CType::Void => hir::Type::Nothing,
        }
    }

    pub fn to_libffi_type(self) -> libffi::Type {
        match self {
            CType::Char => libffi::Type::c_schar(),
            CType::Int => libffi::Type::c_int(),
            CType::Uint => libffi::Type::c_uint(),
            CType::SizeT => libffi::Type::usize(),
            CType::UintPtrT => libffi::Type::pointer(),
            CType::Int32T => libffi::Type::i32(),
            CType::Uint32T => libffi::Type::u32(),
            CType::Int64T => libffi::Type::i64(),
            CType::Uint64T => libffi::Type::u64(),
            CType::Void => libffi::Type::void(),
        }
    }

    pub const fn is_signed(&self) -> bool {
        matches!(
            self,
            CType::Char | CType::Int | CType::Int32T | CType::Int64T
        )
    }
}
