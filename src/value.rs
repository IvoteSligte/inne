use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use crate::hir::TypeId;

pub type Int = i64;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    Nothing,
    Int(Int),
    Bool(bool),
    Char(char),
    List { ptr: Ptr<List>, is_string: bool },
    Map(Ptr<Map>),
    Range { start: Int, end: Int },
    Struct(Ptr<Struct>),
    Enum(Ptr<Enum>),
}

impl Value {
    pub fn new_list(elements: impl IntoIterator<Item = Value>, is_string: bool) -> Self {
        let elements = elements.into_iter().collect::<List>();
        Self::List {
            ptr: create_pointer(elements),
            is_string,
        }
    }

    pub fn new_string(text: impl IntoIterator<Item = char>) -> Self {
        let elements = text.into_iter().map(Value::Char);
        Self::new_list(elements, true)
    }

    pub fn new_map(pairs: impl IntoIterator<Item = (Value, Value)>) -> Self {
        Self::Map(create_pointer(pairs.into_iter().collect()))
    }

    pub fn new_struct(r#struct: Struct) -> Self {
        Self::Struct(create_pointer(r#struct))
    }

    pub fn new_enum(r#enum: Enum) -> Self {
        Self::Enum(create_pointer(r#enum))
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
            Constant::Struct { type_id, fields } => Self::new_struct(Struct {
                type_id,
                fields: fields.into_iter().map(Self::from).collect(),
            }),
            Constant::Enum {
                type_id,
                variant_index,
                payload,
            } => Self::new_enum(Enum {
                type_id,
                variant_index,
                payload: payload.map(|payload| Self::from(*payload)),
            }),
        }
    }
}

type Ptr<T> = Rc<RefCell<T>>;

pub type List = Vec<Value>;
// TODO: have Map preserve insertion order (and just use a hashmap internally)
pub type Map = BTreeMap<Value, Value>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Struct {
    pub type_id: TypeId,
    pub fields: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Enum {
    pub type_id: TypeId,
    pub variant_index: usize,
    pub payload: Option<Value>,
}

#[derive(Debug)]
pub enum ValueOrPtr {
    Value(Value),
    /// Pointer to a value on the stack.
    /// Only valid for the duration of the current function.
    Ptr(usize),
    FieldPtr {
        ptr: Ptr<Struct>,
        field_index: usize,
    },
    ListIndexPtr {
        ptr: Ptr<List>,
        index: usize,
    },
    MapValuePtr {
        ptr: Ptr<Map>,
        key: Value,
    },
    ListIter {
        ptr: Ptr<List>,
        index: usize,
    },
    MapIter(MapIter),
}

impl ValueOrPtr {
    pub const NOTHING: Self = Self::Value(Value::Nothing);

    pub const fn is_nothing(&self) -> bool {
        matches!(self, ValueOrPtr::Value(Value::Nothing))
    }
}

impl From<Value> for ValueOrPtr {
    fn from(value: Value) -> Self {
        Self::Value(value)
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

pub fn create_pointer<T>(value: T) -> Ptr<T> {
    Rc::new(RefCell::new(value))
}

// Necessary to make Mir Send + Sync because Value is neither (due to Rc).
#[derive(Debug, Clone)]
pub enum Constant {
    Nothing,
    Int(Int),
    Bool(bool),
    Char(char),
    List {
        elements: Vec<Self>,
        is_string: bool,
    },
    Map(Vec<(Self, Self)>),
    Range {
        start: Int,
        end: Int,
    },
    Struct {
        type_id: TypeId,
        fields: Vec<Self>,
    },
    Enum {
        type_id: TypeId,
        variant_index: usize,
        payload: Option<Box<Self>>,
    },
}
