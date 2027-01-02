use crate::hir;

use libffi::middle as libffi;

macro_rules! def_c_type {
    { $($name:ident: $type:ty = $string:literal),*$(,)? } => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum CType {
            $($name,)*
            Void,
            Struct(CStructType),
        }

        impl CType {
            pub fn size(&self) -> usize {
                match self {
                    $(Self::$name => size_of::<$type>(),)*
                    Self::Void => 0,
                    Self::Struct(r#struct) => r#struct.size(),
                }
            }

            pub fn align(&self) -> usize {
                match self {
                    $(Self::$name => align_of::<$type>(),)*
                    Self::Void => align_of::<()>(),
                    Self::Struct(r#struct) => r#struct.align(),
                }
            }
        }

        impl std::fmt::Display for CType {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self {
                    $(Self::$name => $string,)*
                    Self::Void => "void",
                    Self::Struct(r#struct) => return r#struct.fmt(f),
                })
            }
        }

        impl TryFrom<&str> for CType {
            type Error = ();

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                match value {
                    $($string => Ok(Self::$name),)*
                    "void" => Ok(Self::Void),
                    _ => Err(())
                }
            }
        }

        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum CValue {
            $($name($type),)*
            Void,
            Struct(CStructValue)
        }

        impl CValue {
            pub fn as_libffi_arg(&self) -> libffi::Arg<'_> {
                match self {
                    $(Self::$name(value) => libffi::Arg::new(value),)*
                    Self::Void => panic!("Cannot use void as libffi argument"),
                    Self::Struct(r#struct) => r#struct.as_libffi_arg(),
                }
            }

            pub fn as_libffi_ret(&mut self) -> libffi::Ret<'_> {
                match self {
                    $(Self::$name(value) => libffi::Ret::new(value),)*
                    Self::Void => libffi::Ret::void(),
                    Self::Struct(r#struct) => r#struct.as_libffi_ret(),
                }
            }

            pub fn get_field(&self, index: usize) -> Result<Self, GetFieldError> {
                let c_type = match self {
                    $(Self::$name(_) => CType::$name,)*
                    Self::Void => CType::Void,
                    Self::Struct(r#struct) => return r#struct.get_field(index),
                };
                Err(GetFieldError::NotAStruct { c_type })
            }

            pub fn has_type(&self, c_type: &CType) -> bool {
                match (self, c_type) {
                    $((Self::$name(_), CType::$name) => true,)*
                    (Self::Void, CType::Void) => true,
                    (Self::Struct(r#struct), CType::Struct(struct_type)) => {
                        r#struct.r#type == *struct_type
                    }
                    _ => false,
                }
            }

            pub fn get_type(&self) -> CType {
                match self {
                    $(Self::$name(_) => CType::$name,)*
                    Self::Void => CType::Void,
                    Self::Struct(r#struct) => CType::Struct(r#struct.r#type.clone()),
                }
            }
        }

        impl std::fmt::Display for CValue {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    $(Self::$name(value) => write!(f, "({}){:?}", $string, value),)*
                    Self::Void => write!(f, "void"),
                    Self::Struct(r#struct) => r#struct.fmt(f),
                }
            }
        }

        pub enum GetFieldError {
            IndexOutOfBounds { num_fields: usize },
            NotAStruct { c_type: CType }
        }

        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct CStructValue {
            bytes: Vec<u8>,
            r#type: CStructType,
        }

        impl CStructValue {
            pub fn new(r#type: CStructType) -> Self {
                let bytes = vec![0u8; r#type.size()];
                // The allocation should be aligned on all major systems.
                assert!(is_aligned_to(bytes.as_ptr(), r#type.align()));
                Self { bytes, r#type }
            }

            pub fn field_types(&self) -> &[CType] {
                self.r#type.fields()
            }

            pub fn get_field(&self, index: usize) -> Result<CValue, GetFieldError> {
                let Self { bytes, r#type } = self;
                let Some(&offset) = r#type.field_offsets().get(index) else {
                    return Err(GetFieldError::IndexOutOfBounds {
                        num_fields: r#type.fields().len()
                    });
                };
                let field_type = &r#type.fields()[index];
                match field_type {
                    // SAFETY: Alignment is checked.
                    // It should be correct by construction, but Self::Struct
                    // can be filled with garbage as it is public.
                    $(CType::$name => unsafe {
                        let ptr = &bytes[offset] as *const u8 as *const $type;
                        assert!(ptr.is_aligned());
                        Ok(CValue::$name(*ptr))
                    })*
                    CType::Void => Ok(CValue::Void),
                    CType::Struct(struct_type) => {
                        let bytes = bytes[offset..offset + struct_type.size()].to_vec();
                        Ok(CValue::Struct(Self { bytes, r#type: struct_type.clone() } ))
                    }
                }
            }

            pub fn as_libffi_arg(&self) -> libffi::Arg<'_> {
                libffi::Arg::new(self.bytes.as_slice())
            }

            pub fn as_libffi_ret(&mut self) -> libffi::Ret<'_> {
                libffi::Ret::new(self.bytes.as_mut_slice())
            }
        }

        impl std::fmt::Display for CStructValue {
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, "({})0x", self.r#type)?;
                for byte in &self.bytes {
                    write!(f, "{byte:x}")?;
                }
                Ok(())
            }
        }
    }
}

def_c_type! {
    Char: std::ffi::c_char = "char",
    UChar: std::ffi::c_uchar = "uchar",
    Int: std::ffi::c_int = "int",
    Uint: std::ffi::c_uint = "uint",
    Long: std::ffi::c_long = "long",
    ULong: std::ffi::c_long = "ulong",
    LongLong: std::ffi::c_long = "longlong",
    ULongLong: std::ffi::c_long = "ulonglong",
    SizeT: usize = "size_t",
    UintPtrT: usize = "uintptr_t",
    Int8T: i8 = "int8_t",
    Uint8T: u8 = "uint8_t",
    Int16T: i16 = "int16_t",
    Uint16T: u16 = "uint16_t",
    Int32T: i32 = "int32_t",
    Uint32T: u32 = "uint32_t",
    Int64T: i64 = "int64_t",
    Uint64T: u64 = "uint64_t",
}

impl CType {
    pub fn to_inne_type(&self) -> Option<hir::Type> {
        Some(match self {
            CType::Char => hir::Type::Char,
            CType::UChar
            | CType::Int
            | CType::Uint
            | CType::Long
            | CType::ULong
            | CType::LongLong
            | CType::ULongLong
            | CType::SizeT
            | CType::Int8T
            | CType::Uint8T
            | CType::Int16T
            | CType::Uint16T
            | CType::Int32T
            | CType::Uint32T
            | CType::Int64T
            | CType::Uint64T
            | CType::UintPtrT => hir::Type::Int,
            CType::Void => hir::Type::Nothing,
            CType::Struct { .. } => return None,
        })
    }

    pub fn to_libffi_type(&self) -> libffi::Type {
        match self {
            CType::Char => libffi::Type::c_schar(),
            CType::UChar => libffi::Type::c_uchar(),
            CType::Int => libffi::Type::c_int(),
            CType::Uint => libffi::Type::c_uint(),
            CType::Long => libffi::Type::c_long(),
            CType::ULong => libffi::Type::c_ulong(),
            CType::LongLong => libffi::Type::c_longlong(),
            CType::ULongLong => libffi::Type::c_ulonglong(),
            CType::SizeT => libffi::Type::usize(),
            CType::UintPtrT => libffi::Type::pointer(),
            CType::Int8T => libffi::Type::i8(),
            CType::Uint8T => libffi::Type::u8(),
            CType::Int16T => libffi::Type::i16(),
            CType::Uint16T => libffi::Type::u16(),
            CType::Int32T => libffi::Type::i32(),
            CType::Uint32T => libffi::Type::u32(),
            CType::Int64T => libffi::Type::i64(),
            CType::Uint64T => libffi::Type::u64(),
            CType::Void => libffi::Type::void(),
            CType::Struct(r#struct) => {
                libffi::Type::structure(r#struct.fields().iter().map(Self::to_libffi_type))
            }
        }
    }

    pub const fn is_signed(&self) -> bool {
        matches!(
            self,
            CType::Char | CType::Int | CType::Int32T | CType::Int64T
        )
    }
}

/// Should have at least one field, according to the C specification.
#[derive(Debug, Clone)]
pub struct CStructType {
    fields: Vec<CType>,
    size: usize,
    align: usize,
    field_offsets: Vec<usize>,
}

impl CStructType {
    pub fn new(fields: Vec<CType>) -> Self {
        debug_assert!(!fields.is_empty(), "Found a C struct with no fields");
        let mut size = 0;
        let mut align = 1;
        let mut field_offsets = Vec::with_capacity(fields.len());
        for field in &fields {
            let field_size = field.size();
            let field_align = field.align();
            align = align.max(field_align);
            if size % field_align != 0 {
                size += field_align - (size % field_align);
            }
            field_offsets.push(size);
            size += field_size;
        }
        size = size.next_multiple_of(align);
        Self {
            fields,
            size,
            align,
            field_offsets,
        }
    }

    pub const fn fields(&self) -> &[CType] {
        self.fields.as_slice()
    }

    pub const fn size(&self) -> usize {
        self.size
    }

    pub const fn align(&self) -> usize {
        self.align
    }

    pub const fn field_offsets(&self) -> &[usize] {
        self.field_offsets.as_slice()
    }
}

impl PartialEq for CStructType {
    fn eq(&self, other: &Self) -> bool {
        self.fields == other.fields
    }
}

impl Eq for CStructType {}

impl PartialOrd for CStructType {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CStructType {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.fields.cmp(&other.fields)
    }
}

impl std::hash::Hash for CStructType {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.fields.hash(state)
    }
}

impl std::fmt::Display for CStructType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("struct { ")?;
        utils::write_comma_separated(f, &self.fields)?;
        f.write_str(" }")
    }
}

/// ptr::is_aligned_to, but stable.
fn is_aligned_to<T>(ptr: *const T, align: usize) -> bool {
    if !align.is_power_of_two() {
        panic!("is_aligned_to: align is not a power-of-two");
    }
    ptr.addr() & (align - 1) == 0
}
