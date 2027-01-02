use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use libffi::middle as libffi;

use crate::{
    ffi::{CStructValue, CValue},
    hir::TypeId,
};

pub use crate::mir::{CType, Constant, ConstantVariant, Int};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    Nothing,
    Int(Int),
    Bool(bool),
    Char(char),
    List { ptr: Ptr<List>, is_string: bool },
    Map(Ptr<Map>),
    Range { start: Int, end: Int },
    EnumStruct(Ptr<EnumStruct>),
    CValue(CValue),
    CType(CType),
    Dll(Ptr<Dll>),
    DllFunc(Ptr<DllFunc>),
}

impl Value {
    pub fn new_list(elements: impl IntoIterator<Item = Value>, is_string: bool) -> Self {
        let elements = elements.into_iter().collect::<List>();
        Self::List {
            ptr: new_ptr(elements),
            is_string,
        }
    }

    pub fn new_string(text: impl IntoIterator<Item = char>) -> Self {
        let elements = text.into_iter().map(Value::Char);
        Self::new_list(elements, true)
    }

    pub fn new_map(pairs: impl IntoIterator<Item = (Value, Value)>) -> Self {
        Self::Map(new_ptr(pairs.into_iter().collect()))
    }

    pub fn new_enum_struct(r#type: EnumStruct) -> Self {
        Self::EnumStruct(new_ptr(r#type))
    }
}

impl From<Constant> for Value {
    fn from(value: Constant) -> Self {
        match value {
            Constant::Nothing => Self::Nothing,
            Constant::Int(int) => Self::Int(int),
            Constant::Bool(bool) => Self::Bool(bool),
            Constant::Char(char) => Self::Char(char),
            Constant::List {
                elements,
                is_string,
            } => Self::new_list(elements.into_iter().map(Self::from), is_string),
            Constant::Map(items) => Self::new_map(
                items
                    .into_iter()
                    .map(|(key, value)| (Self::from(key), Self::from(value))),
            ),
            Constant::Range { start, end } => Self::Range { start, end },
            Constant::Type {
                type_id,
                variant,
                fields,
            } => Self::new_enum_struct(EnumStruct {
                type_id,
                fields: fields.into_iter().map(Self::from).collect(),
                variant: variant.map(|ConstantVariant { index, payload }| Variant {
                    index,
                    payload: payload.map(|payload| Self::from(*payload)),
                }),
            }),
            Constant::CType(c_type) => Self::CType(c_type),
        }
    }
}

pub type Ptr<T> = Rc<RefCell<T>>;

pub type List = Vec<Value>;
// TODO: have Map preserve insertion order (and just use a hashmap internally)
pub type Map = BTreeMap<Value, Value>;

/// Combined struct+enum type.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct EnumStruct {
    pub type_id: TypeId,
    pub variant: Option<Variant>,
    pub fields: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Variant {
    pub index: usize,
    pub payload: Option<Value>,
}

#[derive(Debug)]
pub enum Slot {
    Value(Value),
    Ptr(PtrKind),
    ListIter { ptr: Ptr<List>, index: usize },
    MapIter(MapIter),
}

impl Slot {
    pub const NOTHING: Self = Self::Value(Value::Nothing);

    pub const fn is_nothing(&self) -> bool {
        matches!(self, Slot::Value(Value::Nothing))
    }

    pub fn to_value(self) -> Value {
        match self {
            Self::Value(value) => value,
            _ => unreachable!(),
        }
    }

    pub fn to_value_ref(&self) -> &Value {
        match self {
            Self::Value(value) => value,
            _ => unreachable!(),
        }
    }

    pub fn to_ptr(self) -> PtrKind {
        match self {
            Self::Ptr(ptr) => ptr,
            _ => unreachable!(),
        }
    }

    pub fn to_ptr_ref(&self) -> &PtrKind {
        match self {
            Self::Ptr(ptr) => ptr,
            _ => unreachable!(),
        }
    }
}

impl From<Value> for Slot {
    fn from(value: Value) -> Self {
        Self::Value(value)
    }
}

impl From<PtrKind> for Slot {
    fn from(ptr: PtrKind) -> Self {
        Self::Ptr(ptr)
    }
}

#[derive(Debug, Clone)]
pub enum PtrKind {
    /// Pointer to a value on the stack.
    /// Only valid for the duration of the current function.
    Stack(usize),
    Field {
        ptr: Ptr<EnumStruct>,
        field_index: usize,
    },
    VariantPayload {
        ptr: Ptr<EnumStruct>,
    },
    ListIndex {
        ptr: Ptr<List>,
        index: usize,
    },
    MapValue {
        ptr: Ptr<Map>,
        key: Value,
    },
}

pub enum PtrDeref<'a> {
    Ref(&'a Value),
    Cell(std::cell::Ref<'a, Value>),
}

impl std::ops::Deref for PtrDeref<'_> {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Ref(value) => value,
            Self::Cell(guard) => guard,
        }
    }
}

/// Wrapper around a [BTreeMap] iterator that implements traits that all [Value]s must have.
/// These traits should not be used, however.
#[derive(Debug)]
pub struct MapIter(pub std::collections::btree_map::IntoKeys<Value, Value>);

impl Clone for MapIter {
    fn clone(&self) -> Self {
        unreachable!("MapIter cannot be cloned")
    }
}

impl PartialEq for MapIter {
    fn eq(&self, _other: &Self) -> bool {
        unreachable!("MapIter cannot be compared for equality")
    }
}

impl Eq for MapIter {}

impl PartialOrd for MapIter {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MapIter {
    fn cmp(&self, _other: &Self) -> std::cmp::Ordering {
        unreachable!("MapIter cannot be compared for ordering")
    }
}

#[derive(Debug)]
pub struct Dll {
    pub path: String,
    pub inner: libloading::Library,
}

impl PartialEq for Dll {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for Dll {}

impl PartialOrd for Dll {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Dll {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.path.cmp(&other.path)
    }
}

#[derive(Debug, Clone)]
pub struct DllFunc {
    /// Ensures that the DLL is kept alive while this function may be called.
    dll: Ptr<Dll>,
    pub name: String,
    cif: libffi::Cif,
    arg_types: Vec<CType>,
    return_type: CType,
    symbol: *mut std::ffi::c_void,
}

impl DllFunc {
    /// Assumes that `symbol` is a valid pointer and corresponds to a function in `dll`.
    pub unsafe fn new(
        dll: Ptr<Dll>,
        symbol: *mut std::ffi::c_void,
        name: String,
        arg_types: Vec<CType>,
        return_type: CType,
    ) -> Self {
        let cif = libffi::Cif::new(
            arg_types.iter().map(CType::to_libffi_type),
            return_type.to_libffi_type(),
        );
        Self {
            dll,
            name,
            cif,
            arg_types,
            return_type,
            symbol,
        }
    }

    pub fn dll(&self) -> &Ptr<Dll> {
        &self.dll
    }

    pub fn arg_types(&self) -> &[CType] {
        &self.arg_types
    }

    pub fn return_type(&self) -> &CType {
        &self.return_type
    }

    pub unsafe fn call<'a, I>(&self, args: I) -> Result<CValue, DllFuncCallError>
    where
        I: IntoIterator<Item = &'a CValue>,
        I::IntoIter: ExactSizeIterator,
    {
        unsafe {
            let arg_iter = args.into_iter();
            if arg_iter.len() != self.arg_types.len() {
                return Err(DllFuncCallError::InvalidArgCount {
                    expected: self.arg_types.len(),
                    found: arg_iter.len(),
                });
            }
            let args = arg_iter
                .zip(&self.arg_types)
                .enumerate()
                .map(|(index, (c_value, expected_c_type))| {
                    debug_assert!(!matches!(c_value, CValue::Void));
                    if !c_value.has_type(expected_c_type) {
                        return Err(DllFuncCallError::InvalidArgType {
                            index,
                            expected: expected_c_type.clone(),
                            found: c_value.get_type(),
                        });
                    }
                    Ok(c_value.as_libffi_arg())
                })
                .collect::<Result<Vec<libffi::Arg>, _>>()?;
            let code_ptr = libffi::CodePtr(self.symbol);
            macro_rules! call {
                ($($variant:ident),*$(,)?) => {
                    match &self.return_type {
                        $(CType::$variant => CValue::$variant(
                            self.cif.call(code_ptr, &args),
                        ),)*
                        CType::Void => {
                            self.cif.call_return_into(code_ptr, &args, libffi::Ret::void());
                            CValue::Void
                        },
                        CType::Struct(struct_type) => {
                            let mut return_value = CStructValue::new(struct_type.clone());
                            self.cif.call_return_into(
                                code_ptr,
                                &args,
                                return_value.as_libffi_ret(),
                            );
                            CValue::Struct(return_value)
                        }
                    }
                }
            }
            Ok(call!(
                Char, UChar, Int, Uint, Long, ULong, LongLong, ULongLong, SizeT, UintPtrT, Int8T,
                Uint8T, Int16T, Uint16T, Int32T, Uint32T, Int64T, Uint64T
            ))
        }
    }
}

impl PartialEq for DllFunc {
    fn eq(&self, other: &Self) -> bool {
        self.dll == other.dll && self.name == other.name
    }
}

impl Eq for DllFunc {}

impl PartialOrd for DllFunc {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DllFunc {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match self.dll.cmp(&other.dll) {
            core::cmp::Ordering::Equal => {}
            ord => return ord,
        }
        self.name.cmp(&other.name)
    }
}

pub enum DllFuncCallError {
    InvalidArgCount {
        expected: usize,
        found: usize,
    },
    InvalidArgType {
        index: usize,
        expected: CType,
        found: CType,
    },
}

pub fn new_ptr<T>(value: T) -> Ptr<T> {
    Rc::new(RefCell::new(value))
}
