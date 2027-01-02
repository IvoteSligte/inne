use crate::{
    Mir,
    ffi::{CStructType, CValue, GetFieldError},
    mir::*,
};

// TODO: Inne-native panics, so that the user actually gets a stack trace and the compiler doesn't crash.

pub mod value;

use value::{Dll, DllFunc, DllFuncCallError, Int, PtrDeref, PtrKind, Slot, Value};

const NOTHING: Slot = Slot::NOTHING;

use std::{
    io::{Stdout, Write as _, stdout},
    mem::discriminant,
    ops::{Deref, DerefMut},
};

macro_rules! let_unwrap {
    ($pattern:pat = $expr:expr) => {
        let $pattern = $expr else { unreachable!() };
    };
}

fn unwrap_char(value: &Value) -> char {
    let_unwrap!(Value::Char(char) = value);
    *char
}

pub struct Interpreter<'ir> {
    types: &'ir [TypeInfo],
    funcs: &'ir [Func],
    stack: Vec<Slot>,
    frame_start: usize,
    frame_end: usize,
}

impl<'ir> Interpreter<'ir> {
    pub fn run(mir: &'ir Mir) {
        let mut _self = Self {
            types: &mir.types,
            funcs: &mir.funcs,
            stack: (0..mir.num_globals + 1).map(|_| NOTHING).collect(),
            frame_start: mir.num_globals,
            frame_end: mir.num_globals + 1,
        };
        // Index 0 on the stack *after the globals* is reserved for
        // the return value of the %start function (Nothing).
        let start_func_id = mir.funcs.len() - 1;
        debug_assert_eq!(&mir.funcs[start_func_id].name, "%start");
        let return_index = mir.num_globals;
        _self.stack[return_index] = _self
            .call_func(FuncId(start_func_id), &[], true)
            .unwrap()
            .into();
        debug_assert!(
            _self.stack[return_index].is_nothing(),
            "%start returned {:?}, expected Nothing",
            _self.stack[return_index]
        );
    }

    /// Assumes that the stack frame is set to the given ID's frame.
    fn get(&self, id: LocalId) -> &Slot {
        debug_assert_ne!(id, LocalId::RETURN_VALUE);
        debug_assert!(id.get() < self.frame_end - self.frame_start);
        &self.stack[self.frame_start + id.get()]
    }

    /// Assumes that the stack frame is set to the given ID's frame.
    /// Assumes that if `id` is [LocalId::RETURN_VALUE], that it is only written to, not read.
    fn get_mut(&mut self, id: LocalId) -> &mut Slot {
        debug_assert_ne!(id, LocalId::RETURN_VALUE);
        debug_assert!(id.get() < self.frame_end - self.frame_start);
        &mut self.stack[self.frame_start + id.get()]
    }

    /// Assumes that the stack frame is set to the given ID's frame.
    #[must_use]
    fn take(&mut self, id: LocalId) -> Slot {
        std::mem::replace(self.get_mut(id), NOTHING)
    }

    /// Assumes that the stack frame is set to the given ID's frame.
    fn get_value(&self, id: LocalId) -> &Value {
        self.get(id).to_value_ref()
    }

    #[must_use]
    fn take_value(&mut self, id: LocalId) -> Value {
        self.take(id).to_value()
    }

    fn deref_ptr<'a>(&'a self, ptr: &'a PtrKind) -> PtrDeref<'a> {
        fn map<T>(ptr: &value::Ptr<T>, f: impl FnOnce(&T) -> &Value) -> PtrDeref<'_> {
            PtrDeref::Cell(std::cell::Ref::map(ptr.borrow(), f))
        }

        match ptr {
            PtrKind::Stack(abs_id) => PtrDeref::Ref(self.stack[*abs_id].to_value_ref()),
            PtrKind::Field { ptr, field_index } => {
                map(ptr, |enum_struct| &enum_struct.fields[*field_index])
            }
            PtrKind::VariantPayload { ptr } => map(ptr, |enum_struct| {
                enum_struct
                    .variant
                    .as_ref()
                    .unwrap()
                    .payload
                    .as_ref()
                    .unwrap()
            }),
            PtrKind::ListIndex { ptr, index } => map(ptr, |list| &list[*index]),
            PtrKind::MapValue { ptr, key } => map(ptr, |map| &map[key]),
        }
    }

    #[must_use]
    fn get_deref(&self, id: LocalId) -> PtrDeref<'_> {
        match self.get(id) {
            Slot::Value(value) => PtrDeref::Ref(value),
            Slot::Ptr(ptr) => self.deref_ptr(ptr),
            _ => unreachable!(),
        }
    }

    fn take_string(&self, id: LocalId) -> String {
        let_unwrap!(
            Value::List {
                ptr,
                is_string: true,
            } = self.get_value(id)
        );
        ptr.borrow().iter().map(unwrap_char).collect()
    }

    /// Assumes that the stack frame is set to the given ID's frame.
    fn set(&mut self, id: LocalId, value: impl Into<Slot>) {
        self.stack[self.frame_start + id.get()] = value.into();
    }

    fn run_blocks(&mut self, blocks: &[Block]) {
        let mut block_index = 0;
        while block_index < blocks.len() {
            let block = &blocks[block_index];
            for stmt in &block.stmts {
                self.run_stmt(stmt);
            }
            block_index = match &block.branch {
                Branch::Jump(target) => target.get(),
                Branch::Cond {
                    cond,
                    true_target,
                    false_target,
                } => match self.get_value(*cond) {
                    Value::Bool(true) => true_target.get(),
                    Value::Bool(false) => false_target.get(),
                    Value::Nothing => unreachable!("'Nothing' was used as condition."),
                    _ => unreachable!("A non-boolean type was used as condition."),
                },
                Branch::Return => break,
            };
        }
    }

    fn run_stmt(&mut self, stmt: &Stmt) {
        // TODO: arithmetic overflow checks
        let value_or_ptr: Slot = match &stmt.op {
            Op::Assign { target, value } => {
                let value = self.take_value(*value);
                // TODO: out-of-bounds checks
                match self.take(*target).to_ptr() {
                    PtrKind::Stack(abs_id) => self.stack[abs_id] = value.into(),
                    PtrKind::Field { ptr, field_index } => {
                        ptr.borrow_mut().fields[field_index] = value;
                    }
                    PtrKind::VariantPayload { ptr } => {
                        *ptr.borrow_mut()
                            .variant
                            .as_mut()
                            .unwrap()
                            .payload
                            .as_mut()
                            .unwrap() = value
                    }
                    PtrKind::ListIndex { ptr, index } => ptr.borrow_mut()[index] = value,
                    PtrKind::MapValue { ptr, key } => {
                        ptr.borrow_mut().insert(key.clone(), value);
                    }
                };
                NOTHING
            }
            Op::AssignToGlobal { target, value } => {
                let value = self.take_value(*value);
                debug_assert!(self.frame_start > target.get());
                self.stack[target.get()] = value.into();
                NOTHING
            }
            Op::Add(binary) => self.int_op(binary, |l, r| l + r),
            Op::Sub(binary) => self.int_op(binary, |l, r| l - r),
            Op::Mul(binary) => self.int_op(binary, |l, r| l * r),
            Op::Div(binary) => self.int_op(binary, |l, r| l / r),
            Op::Mod(binary) => self.int_op(binary, |l, r| l % r),
            Op::Lt(binary) => self.cmp_op(binary, |l, r| l < r),
            Op::Leq(binary) => self.cmp_op(binary, |l, r| l <= r),
            Op::Gt(binary) => self.cmp_op(binary, |l, r| l > r),
            Op::Geq(binary) => self.cmp_op(binary, |l, r| l >= r),
            Op::Eq(Binary { left, right }) => {
                let left = self.take_value(*left);
                let right = self.take_value(*right);
                debug_assert_eq!(discriminant(&left), discriminant(&right));
                Value::Bool(left == right).into()
            }
            Op::Neq(Binary { left, right }) => {
                let left = self.take_value(*left);
                let right = self.take_value(*right);
                debug_assert_eq!(discriminant(&left), discriminant(&right));
                Value::Bool(left != right).into()
            }
            Op::And(Binary { left, right }) => {
                let_unwrap!(
                    (Value::Bool(left), Value::Bool(right)) =
                        (self.take_value(*left), self.take_value(*right))
                );
                Value::Bool(left && right).into()
            }
            Op::Or(Binary { left, right }) => {
                let_unwrap!(
                    (Value::Bool(left), Value::Bool(right)) =
                        (self.take_value(*left), self.take_value(*right))
                );
                Value::Bool(left || right).into()
            }
            Op::Neg(value) => {
                let_unwrap!(Value::Int(int) = self.take_value(*value));
                Value::Int(-int).into()
            }
            Op::Not(value) => {
                let_unwrap!(Value::Bool(bool) = self.take_value(*value));
                Value::Bool(!bool).into()
            }
            Op::Constant(value) => Value::from(value.clone()).into(),
            Op::Call { func_id, args } => self.call_func(*func_id, args, true).unwrap().into(),
            Op::Print { args, newline } => {
                struct StdoutWriter(Stdout);

                impl std::fmt::Write for StdoutWriter {
                    fn write_str(&mut self, s: &str) -> std::fmt::Result {
                        self.0.write_all(s.as_bytes()).map_err(|_| std::fmt::Error)
                    }
                }

                let mut writer = StdoutWriter(stdout());
                for (i, arg_id) in args.iter().enumerate() {
                    if i > 0 {
                        std::fmt::Write::write_str(&mut writer, " ").unwrap();
                    }
                    let value_guard = self.get_deref(*arg_id);
                    self.write_value(&mut writer, &value_guard, false).unwrap();
                }
                if *newline {
                    std::fmt::Write::write_str(&mut writer, "\n").unwrap();
                }
                for arg in args.iter() {
                    self.call_drop(*arg);
                }
                NOTHING
            }
            Op::Len(collection) => {
                let len = match self.get_deref(*collection).deref() {
                    Value::List { ptr, is_string: _ } => ptr.borrow().len(),
                    Value::Map(ptr) => ptr.borrow().len(),
                    _ => unreachable!(),
                }
                .try_into()
                .unwrap();
                self.call_drop(*collection);
                Value::Int(len).into()
            }
            Op::Contains { collection, key } => {
                let key = self.take_value(*key);
                let contains = match self.get_deref(*collection).deref() {
                    Value::List { ptr, is_string: _ } => ptr.borrow().contains(&key),
                    Value::Map(ptr) => ptr.borrow().contains_key(&key),
                    _ => unreachable!(),
                };
                Value::Bool(contains).into()
            }
            Op::Push { list, value } => {
                let value = self.take_value(*value);
                let list_value_guard = self.get_deref(*list);
                let_unwrap!(Value::List { ptr, is_string: _ } = list_value_guard.deref());
                ptr.borrow_mut().push(value);
                NOTHING
            }
            Op::Insert { map, key, value } => {
                let key = self.take_value(*key);
                let value = self.take_value(*value);
                let map_value_guard = self.get_deref(*map);
                let_unwrap!(Value::Map(ptr) = map_value_guard.deref());
                ptr.borrow_mut().insert(key, value);
                NOTHING
            }
            Op::RemoveAt { list, index } => {
                let_unwrap!(Value::Int(index) = self.take_value(*index));
                let list_value_guard = self.get_deref(*list);
                let_unwrap!(Value::List { ptr, is_string: _ } = list_value_guard.deref());
                let mut list = ptr.borrow_mut();
                if index < 0 || index > list.len() as i64 {
                    todo!("overflow check")
                }
                list.remove(index as _).into()
            }
            Op::Format { args } => {
                let mut out = String::new();
                for arg in args {
                    let value = self.get_deref(*arg);
                    self.write_value(&mut out, &value, false).unwrap();
                }
                for arg in args {
                    self.call_drop(*arg);
                }
                Value::new_string(out.chars()).into()
            }
            Op::Range { start, end } => {
                let_unwrap!(
                    (Value::Int(start), Value::Int(end)) =
                        (self.take_value(*start), self.take_value(*end))
                );
                Value::Range { start, end }.into()
            }
            Op::IntoIter(iter) => {
                let value = match self.get(*iter) {
                    Slot::Value(_) => self.take(*iter).to_value(),
                    Slot::Ptr(_) => self.call_copy(*iter),
                    _ => unreachable!(),
                };
                match value {
                    Value::Range { start, end } => Value::Range { start, end }.into(),
                    Value::List { ptr, is_string: _ } => Slot::ListIter {
                        ptr: ptr.clone(),
                        index: 0,
                    },
                    Value::Map(ptr) => {
                        Slot::MapIter(value::MapIter(value::Map::into_keys(ptr.borrow().clone())))
                    }
                    _ => unreachable!(),
                }
            }
            Op::Next { target, iter } => {
                let is_not_empty = match self.get_mut(*iter) {
                    Slot::Value(Value::Range { start, end }) => {
                        let is_not_empty = *start < *end;
                        if is_not_empty {
                            let value = *start;
                            *start += 1;
                            self.set(*target, Value::Int(value));
                        }
                        is_not_empty
                    }
                    Slot::ListIter { ptr, index } => {
                        let is_not_empty = *index < ptr.borrow().len();
                        if is_not_empty {
                            let value = ptr.borrow()[*index].clone();
                            *index += 1;
                            self.set(*target, value);
                        }
                        is_not_empty
                    }
                    Slot::MapIter(iter) => {
                        let maybe_key = iter.0.next();
                        let is_not_empty = maybe_key.is_some();
                        if let Some(key) = maybe_key {
                            self.set(*target, key);
                        }
                        is_not_empty
                    }
                    _ => unreachable!(),
                };
                Value::Bool(is_not_empty).into()
            }
            Op::List(elements) => Value::new_list(
                elements.iter().map(|&local_id| self.take_value(local_id)),
                false,
            )
            .into(),
            Op::Map(pairs) => Value::new_map(
                pairs
                    .iter()
                    .map(|&pair| (self.take_value(pair.key), self.take_value(pair.value))),
            )
            .into(),
            Op::EnumStruct {
                type_id,
                variant,
                fields,
            } => Value::new_enum_struct(value::EnumStruct {
                type_id: *type_id,
                variant: variant
                    .as_ref()
                    .map(|Variant { index, payload }| value::Variant {
                        index: *index,
                        payload: payload.map(|local_id| self.take_value(local_id)),
                    }),
                fields: fields
                    .iter()
                    .map(|local_id| self.take_value(*local_id))
                    .collect(),
            })
            .into(),
            Op::IsVariant {
                expr,
                variant_index,
            } => match self.get_value(*expr) {
                Value::EnumStruct(ptr) => {
                    let value = ptr.borrow();
                    let variant = value.variant.as_ref().unwrap();
                    Value::Bool(variant.index == *variant_index).into()
                }
                _ => unreachable!(),
            },
            Op::GetPayload(expr) => match self.get_value(*expr) {
                // What a nightmare.
                Value::EnumStruct(ptr) => ptr
                    .borrow()
                    .variant
                    .as_ref()
                    .unwrap()
                    .payload
                    .clone()
                    .unwrap()
                    .into(),
                _ => unreachable!(),
            },
            Op::PointToLocal(local_id) => {
                Slot::Ptr(PtrKind::Stack(self.frame_start + local_id.get()))
            }
            Op::PointToIndex { collection, index } =>
            // TODO: check Int->usize casts and out-of-bounds
            {
                let index = self.take_value(*index);
                match (self.get_deref(*collection).deref(), index) {
                    (Value::List { ptr, .. }, Value::Int(index)) => Slot::Ptr(PtrKind::ListIndex {
                        ptr: ptr.clone(),
                        index: index as _,
                    }),
                    (Value::Map(ptr), key) => Slot::Ptr(PtrKind::MapValue {
                        ptr: ptr.clone(),
                        key,
                    }),
                    _ => unreachable!(),
                }
            }
            Op::PointToField { expr, field_index } => match self.get_deref(*expr).deref() {
                Value::EnumStruct(ptr) => Slot::Ptr(PtrKind::Field {
                    ptr: ptr.clone(),
                    field_index: *field_index,
                }),
                _ => unreachable!(),
            },
            Op::Copy(local_id) => self.call_copy(*local_id).into(),
            Op::Global(global_id) => self
                .with_stack_frame(2, |s| {
                    let ptr = PtrKind::Stack(global_id.get());
                    s.set(LocalId(1), ptr);
                    s.call_copy(LocalId(1))
                })
                .into(),
            Op::ProjectDir { path } => Value::new_string(path.chars()).into(),
            Op::Nothing => Value::Nothing.into(),
            Op::Drop(local_id) => {
                self.call_drop(*local_id);
                NOTHING
            }
            Op::DropInPlace(local_id) => {
                self.call_drop_in_place(*local_id);
                NOTHING
            }
            Op::ToChar(local_id) => {
                let_unwrap!(Value::Int(int) = self.take_value(*local_id));
                let Ok(u32) = int.try_into() else {
                    panic!("Cannot convert out-of-bounds int '{int}' to 'char'");
                };
                let Some(char) = char::from_u32(u32) else {
                    panic!("Integer '{u32}' is not a valid char.");
                };
                Value::Char(char).into()
            }
            Op::ToInt(local_id) => {
                let_unwrap!(Value::Char(char) = self.get_value(*local_id));
                Value::Int(Int::from(*char as u32)).into()
            }
            Op::ToC { value, c_type } => {
                let value = self.take_value(*value);
                Value::CValue(self.value_to_c_value(value, c_type)).into()
            }
            Op::FromC { value, c_type: _ } => {
                let Value::CValue(c_value) = self.take_value(*value) else {
                    unreachable!()
                };
                macro_rules! to_int_checked {
                    ($value:ident) => {
                        match Int::try_from($value) {
                            Ok(int) => Value::Int(int),
                            Err(_) => panic!("C value '{}' does not fit in an Inne int", $value),
                        }
                    };
                }
                match c_value {
                    // C characters fit in u8.
                    CValue::Char(c_char) => Value::Char(char::from(c_char as u8)),
                    CValue::UChar(c_int) => Value::Int(c_int as _),
                    CValue::Int(c_int) => to_int_checked!(c_int),
                    CValue::Uint(c_int) => to_int_checked!(c_int),
                    CValue::Long(c_int) => to_int_checked!(c_int),
                    CValue::ULong(c_int) => to_int_checked!(c_int),
                    CValue::LongLong(c_int) => to_int_checked!(c_int),
                    CValue::ULongLong(c_int) => to_int_checked!(c_int),
                    CValue::SizeT(c_int) | CValue::UintPtrT(c_int) => to_int_checked!(c_int),
                    CValue::Int8T(c_int) => Value::Int(c_int as _),
                    CValue::Uint8T(c_int) => Value::Int(c_int as _),
                    CValue::Int16T(c_int) => Value::Int(c_int as _),
                    CValue::Uint16T(c_int) => Value::Int(c_int as _),
                    CValue::Int32T(c_int) => Value::Int(c_int as _),
                    CValue::Uint32T(c_int) => Value::Int(c_int as _),
                    CValue::Int64T(c_int) => Value::Int(c_int),
                    CValue::Uint64T(c_int) => to_int_checked!(c_int),
                    CValue::Void => Value::Nothing,
                    CValue::Struct { .. } => unreachable!(),
                }
                .into()
            }
            Op::CGetField { value, field_index } => {
                let_unwrap!(Value::Int(field_index) = self.take_value(*field_index));
                let value_guard = self.get_deref(*value);
                let_unwrap!(Value::CValue(c_value) = value_guard.deref());

                let Ok(field_index) = i64::try_into(field_index) else {
                    // TODO: Inne-native panic
                    panic!("Field index {} is out of bounds", field_index);
                };
                match c_value.get_field(field_index) {
                    Ok(field_value) => Value::CValue(field_value).into(),
                    Err(GetFieldError::IndexOutOfBounds { num_fields }) => {
                        // TODO: Inne-native panic
                        panic!(
                            "Field index {} is out of bounds for type with {} fields",
                            field_index, num_fields
                        );
                    }
                    Err(GetFieldError::NotAStruct { c_type }) => {
                        // TODO: Inne-native panic
                        panic!("Called 'c_get_field' on non-struct type '{c_type}'")
                    }
                }
            }
            Op::CStructType { fields } => {
                let Value::List {
                    ptr,
                    is_string: false,
                } = self.get_value(*fields)
                else {
                    unreachable!()
                };
                let fields = ptr
                    .borrow()
                    .iter()
                    .map(|value| {
                        let Value::CType(field_type) = value else {
                            unreachable!()
                        };
                        field_type.clone()
                    })
                    .collect();
                Value::CType(CType::Struct(CStructType::new(fields))).into()
            }
            // SAFETY: The safety is up to the end user's system.
            //     Since the caller cannot change much about the safety, the function is not marked as unsafe.
            Op::DllOpen { path } => unsafe {
                use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};

                let path_guard = self.get_deref(*path);
                let_unwrap!(
                    Value::List {
                        ptr,
                        is_string: true
                    } = path_guard.deref()
                );
                let mut path = ptr
                    .borrow()
                    .iter()
                    .map(|value| {
                        let_unwrap!(Value::Char(char) = value);
                        *char
                    })
                    .collect::<String>();
                // TODO: also try without prefix and/or suffix?
                // TODO: try with numbers following suffix if an absolute or relative path
                //       is given instead of just a name (e.g. libraylib.so.6.2.0)?
                let file_name_start = path
                    .rfind(std::path::is_separator)
                    .map(|i| i + 1)
                    .unwrap_or(0);
                if !path[file_name_start..].starts_with(DLL_PREFIX) {
                    path.insert_str(file_name_start, DLL_PREFIX);
                }
                if !path.ends_with(DLL_SUFFIX) {
                    path += DLL_SUFFIX;
                }
                let dll = libloading::Library::new(&path).unwrap_or_else(|err| {
                    // TODO: error handling (maybe even give a Result to the user)
                    panic!("Failed to load DLL '{path}': {err}")
                });
                Value::Dll(value::new_ptr(Dll { path, inner: dll })).into()
            },
            Op::DllGetFunc {
                dll,
                name,
                arg_types,
                return_type,
            } => {
                let_unwrap!(
                    Value::List {
                        ptr: arg_types,
                        is_string: false,
                    } = self.take_value(*arg_types)
                );
                let_unwrap!(Value::CType(return_type) = self.take_value(*return_type));
                let dll_guard = self.get_deref(*dll);
                let_unwrap!(Value::Dll(dll) = dll_guard.deref());

                let name = self.take_string(*name);
                let arg_types = arg_types.borrow();
                let arg_types = arg_types
                    .iter()
                    .map(|value| match value {
                        // TODO: Inne-native panic or error
                        Value::CType(CType::Void) => panic!("Cannot use 'void' as argument type"),
                        Value::CType(c_type) => c_type.clone(),
                        _ => unreachable!(),
                    })
                    .collect();
                // SAFETY: The safety is up to the end user.
                //     Since the caller cannot change much about the safety, the run_stmt function is not marked as unsafe.
                unsafe {
                    let dll_borrow = dll.borrow();
                    let symbol: libloading::Symbol<*mut std::ffi::c_void> =
                        dll_borrow.inner.get(&name).unwrap_or_else(|err| {
                            panic!(
                                "Failed to get symbol '{name}' from DLL '{}': {err}",
                                dll_borrow.path
                            )
                        });
                    Value::DllFunc(value::new_ptr(DllFunc::new(
                        dll.clone(),
                        symbol.try_as_raw_ptr().unwrap(),
                        name,
                        arg_types,
                        return_type.clone(),
                    )))
                    .into()
                }
            }
            Op::DllCall { dll_func, arg_list } => {
                let_unwrap!(
                    Value::List {
                        ptr: arg_list,
                        is_string: false,
                    } = self.take_value(*arg_list)
                );
                let dll_func_guard = self.get_deref(*dll_func);
                let_unwrap!(Value::DllFunc(dll_func) = dll_func_guard.deref());

                let dll_func = dll_func.borrow();
                let arg_list = arg_list.borrow();
                let arg_list = arg_list.iter().map(|value| match value {
                    Value::CValue(c_value) => c_value,
                    _ => unreachable!(),
                });
                // SAFETY: The safety is up to the end user.
                //     Since the caller cannot change much about the safety, the run_stmt function is not marked as unsafe.
                match unsafe { dll_func.call(arg_list) } {
                    Ok(return_value) => Value::CValue(return_value).into(),
                    Err(DllFuncCallError::InvalidArgCount { expected, found }) => {
                        panic!(
                            "DLL function '{}' expected {expected} arguments, but found {found}",
                            dll_func.name,
                        )
                    }
                    Err(DllFuncCallError::InvalidArgType {
                        index,
                        expected,
                        found,
                    }) => {
                        panic!(
                            "DLL function '{}' expected '{expected}' at argument index {index}, but found '{found}'",
                            dll_func.name
                        )
                    }
                }
            }
        };
        self.set(stmt.local_id, value_or_ptr);
    }

    fn with_stack_frame<T>(&mut self, frame_len: usize, f: impl FnOnce(&mut Self) -> T) -> T {
        // Push stack frame.
        let prev_frame_start = self.frame_start;
        let prev_frame_end = self.frame_end;
        self.frame_start = self.frame_end;
        self.frame_end = self.frame_start + frame_len;
        if self.stack.len() < self.frame_end {
            self.stack
                .extend((self.stack.len()..self.frame_end).map(|_| NOTHING));
        }
        // Execute code in stack frame.
        let value = f(self);

        // Clean up the stack to make debugging the compiler easier.
        for slot in &mut self.stack[self.frame_start..self.frame_end] {
            *slot = NOTHING;
        }
        // Pop stack frame.
        self.frame_start = prev_frame_start;
        self.frame_end = prev_frame_end;
        // Return value.
        value
    }

    /// `return_value_index` is the index on the stack at which to place the return value.
    #[must_use]
    fn call_func(
        &mut self,
        func_id: FuncId,
        args: &[LocalId],
        has_return_value: bool,
    ) -> Option<Value> {
        let func = &self.funcs[func_id.get()];
        let prev_frame_start = self.frame_start;

        self.with_stack_frame(func.stack_space, |_self| {
            // Default-initialize return value
            _self.stack[_self.frame_start] = NOTHING;
            // Move arguments to function parameter slots
            for (arg, i) in args.iter().zip(1..) {
                _self.stack[_self.frame_start + i] =
                    std::mem::replace(&mut _self.stack[prev_frame_start + arg.get()], NOTHING);
            }
            // Run function.
            _self.run_blocks(&func.blocks);

            // Move return value, if there is one.
            has_return_value
                .then(|| std::mem::replace(&mut _self.stack[_self.frame_start], NOTHING).to_value())
        })
    }

    fn call_drop(&mut self, arg: LocalId) {
        if let Slot::Value(_) = self.get(arg) {
            let ptr = PtrKind::Stack(self.frame_start + arg.get());
            self.with_stack_frame(2, |_self| {
                _self.set(LocalId(1), ptr);
                _self.call_drop_in_place(LocalId(1));
            })
        }
        // Drop the value in Rust as well.
        let _ = self.take(arg);
    }

    fn call_drop_in_place(&mut self, arg: LocalId) {
        let_unwrap!(Slot::Ptr(ptr) = self.get(arg));
        let ptr = ptr.clone();

        self.with_stack_frame(3, |_self| {
            // Only user-defined types (and values containing user-defined types)
            // need special drop handling.
            let guard = _self.deref_ptr(&ptr);
            match guard.deref() {
                Value::EnumStruct(enum_struct_ptr) => {
                    let enum_struct_ptr = enum_struct_ptr.clone();
                    drop(guard);
                    let enum_struct = enum_struct_ptr.borrow();
                    // Check if the type has a drop callback registered.
                    if let Some(on_drop_func_id) = _self.types[enum_struct.type_id.get()].on_drop {
                        _self.set(LocalId(1), Slot::Ptr(ptr));
                        let _ = _self.call_func(on_drop_func_id, &[LocalId(1)], false);
                    }
                    for i in 0..enum_struct.fields.len() {
                        let field_ptr = PtrKind::Field {
                            ptr: enum_struct_ptr.clone(),
                            field_index: i,
                        };
                        _self.set(LocalId(1), Slot::Ptr(field_ptr));
                        _self.call_drop_in_place(LocalId(1));
                    }
                }
                Value::List {
                    ptr,
                    is_string: false,
                } => {
                    let list = std::mem::take(ptr.borrow_mut().deref_mut());
                    drop(guard);
                    for element in list {
                        _self.set(LocalId(1), element);
                        _self.set(LocalId(2), PtrKind::Stack(_self.frame_start + 1));
                        _self.call_drop_in_place(LocalId(2));
                    }
                }
                Value::Map(ptr) => {
                    let map = std::mem::take(ptr.borrow_mut().deref_mut());
                    drop(guard);
                    for (key, value) in map {
                        // Drop key
                        _self.set(LocalId(1), key);
                        _self.set(LocalId(2), PtrKind::Stack(_self.frame_start + 1));
                        _self.call_drop_in_place(LocalId(2));
                        // Drop value
                        _self.set(LocalId(1), value);
                        _self.set(LocalId(2), PtrKind::Stack(_self.frame_start + 1));
                        _self.call_drop_in_place(LocalId(2));
                    }
                }
                _ => {}
            }
        });
    }

    fn int_op(&mut self, binary: &Binary, f: impl FnOnce(Int, Int) -> Int) -> Slot {
        match (self.take_value(binary.left), self.take_value(binary.right)) {
            (Value::Int(left), Value::Int(right)) => Value::Int(f(left, right)).into(),
            (Value::Nothing, _) => unreachable!("Left side is 'Nothing'"),
            (_, Value::Nothing) => unreachable!("Right side is 'Nothing'"),
            _ => unreachable!(),
        }
    }

    fn cmp_op(&mut self, binary: &Binary, f: impl FnOnce(Int, Int) -> bool) -> Slot {
        match (self.take_value(binary.left), self.take_value(binary.right)) {
            (Value::Int(left), Value::Int(right)) => Value::Bool(f(left, right)).into(),
            (Value::Nothing, _) => unreachable!("Left side is 'Nothing'"),
            (_, Value::Nothing) => unreachable!("Right side is 'Nothing'"),
            _ => unreachable!(),
        }
    }

    #[must_use]
    pub fn write_value(
        &self,
        f: &mut impl std::fmt::Write,
        value: &Value,
        is_nested: bool,
    ) -> std::fmt::Result {
        match value {
            Value::Nothing => write!(f, "Nothing"),
            Value::Int(int) => write!(f, "{}", int),
            Value::Bool(bool) => write!(f, "{}", bool),
            Value::Char(char) => write!(f, "{char}"),
            Value::CValue(c_value) => write!(f, "{c_value}"),
            Value::CType(c_type) => write!(f, "c_type:{c_type}"),
            Value::Dll(ptr) => write!(f, "dll:{{ path: {:?} }}", ptr.borrow().path),
            Value::DllFunc(ptr) => {
                let dll_func = ptr.borrow();
                write!(
                    f,
                    "dll_func:{{ dll_path: {:?}, name: {:?} }}",
                    dll_func.dll().borrow().path,
                    dll_func.name
                )
            }
            Value::List { ptr, is_string } => {
                self.write_slice(f, &ptr.borrow(), *is_string, is_nested)
            }
            Value::Map(ptr) => {
                let map = ptr.borrow();
                write!(f, "{{")?;
                for (i, (key, value)) in map.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    self.write_value(f, key, true)?;
                    write!(f, ": ")?;
                    self.write_value(f, value, true)?;
                }
                write!(f, "}}")
            }
            Value::EnumStruct(ptr) => {
                let value = ptr.borrow();
                let TypeInfo {
                    name,
                    field_names,
                    variant_names,
                    on_drop: _,
                    copy_func: _,
                } = &self.types[value.type_id.get()];
                debug_assert_eq!(field_names.len(), value.fields.len());
                write!(f, "{}", name)?;
                if let Some(variant) = &value.variant {
                    debug_assert!(variant.index < variant_names.len());
                    write!(f, ":{}", variant_names[variant.index])?;
                    if let Some(payload) = &variant.payload {
                        write!(f, "(")?;
                        self.write_value(f, &payload, true)?;
                        write!(f, ")")?;
                    }
                }
                if value.variant.is_none() || !field_names.is_empty() {
                    write!(f, ":{{")?;
                    if !field_names.is_empty() {
                        write!(f, " ")?;
                        for (i, (name, value)) in
                            std::iter::zip(field_names, &value.fields).enumerate()
                        {
                            if i > 0 {
                                write!(f, ", ")?;
                            }
                            write!(f, "{name}: ")?;
                            self.write_value(f, value, true)?;
                        }
                        write!(f, " ")?;
                    }
                    write!(f, "}}")?;
                }
                Ok(())
            }
            // Ranges currently cannot be used as values, only as for-loop iterator and in slicing operations.
            Value::Range { .. } => unreachable!(),
        }
    }

    #[must_use]
    fn write_slice(
        &self,
        f: &mut impl std::fmt::Write,
        slice: &[Value],
        is_string: bool,
        is_nested: bool,
    ) -> std::fmt::Result {
        if is_string {
            if is_nested {
                write!(f, "\"")?;
            }
            for value in slice {
                let Value::Char(char) = value else {
                    unreachable!();
                };
                write!(f, "{char}")?;
            }
            if is_nested {
                write!(f, "\"")?;
            }
            Ok(())
        } else {
            write!(f, "[")?;
            for (i, elem) in slice.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                self.write_value(f, elem, true)?;
            }
            write!(f, "]")
        }
    }

    fn call_copy(&mut self, arg: LocalId) -> Value {
        let_unwrap!(Slot::Ptr(ptr) = self.get(arg));
        let guard = self.deref_ptr(ptr);
        match guard.deref() {
            Value::Nothing => Value::Nothing,
            Value::Int(int) => Value::Int(*int),
            Value::Bool(bool) => Value::Bool(*bool),
            Value::Char(char) => Value::Char(*char),
            Value::CValue(c_value) => Value::CValue(c_value.clone()),
            Value::CType(c_type) => Value::CType(c_type.clone()),
            Value::List { ptr, is_string } => {
                let ptr = ptr.clone();
                let is_string = *is_string;
                drop(guard);
                let elements = (0..ptr.borrow().len()).map(|i| {
                    let element_ptr = PtrKind::ListIndex {
                        ptr: ptr.clone(),
                        index: i,
                    };
                    self.set(arg, element_ptr);
                    self.call_copy(arg)
                });
                Value::new_list(elements, is_string)
            }
            Value::Map(map_ptr) => {
                let map_ptr = map_ptr.clone();
                drop(guard);
                self.with_stack_frame(3, |_self| {
                    let mut map = map_ptr.borrow_mut();
                    // This is so complicated because the current copy_func signature takes
                    // a reference to the value to copy and does not check whether it is modified.
                    // This means that copying a map may result in the keys of the original map
                    // changing, so the original map needs to be updated as well.
                    let (updated_map, copied_map) = std::mem::take(map.deref_mut())
                        .into_iter()
                        .map(|(key, value)| {
                            // Copy key.
                            _self.set(LocalId(1), key);
                            _self.set(LocalId(2), PtrKind::Stack(_self.frame_start + 1));
                            let copied_key = _self.call_copy(LocalId(2));
                            let updated_key = _self.take(LocalId(1)).to_value();

                            // Copy value.
                            _self.set(LocalId(1), value);
                            _self.set(LocalId(2), PtrKind::Stack(_self.frame_start + 1));
                            let copied_value = _self.call_copy(LocalId(2));
                            let updated_value = _self.take(LocalId(1)).to_value();

                            ((updated_key, updated_value), (copied_key, copied_value))
                        })
                        .unzip();
                    *map = updated_map;
                    Value::Map(value::new_ptr(copied_map))
                })
            }
            Value::Range { start, end } => Value::Range {
                start: *start,
                end: *end,
            },
            Value::EnumStruct(ptr) => {
                let ptr = ptr.clone();
                drop(guard);
                let enum_struct = ptr.borrow();
                if let Some(copy_func) = self.types[enum_struct.type_id.get()].copy_func {
                    return self.call_func(copy_func, &[arg], true).unwrap();
                }
                let fields = (0..enum_struct.fields.len())
                    .map(|i| {
                        let field_ptr = PtrKind::Field {
                            ptr: ptr.clone(),
                            field_index: i,
                        };
                        self.set(arg, field_ptr);
                        self.call_copy(arg)
                    })
                    .collect();
                let variant = enum_struct.variant.as_ref().map(|variant| {
                    let payload = variant.payload.is_some().then(|| {
                        let payload_ptr = PtrKind::VariantPayload { ptr: ptr.clone() };
                        self.set(arg, payload_ptr);
                        self.call_copy(arg)
                    });
                    value::Variant {
                        index: variant.index,
                        payload,
                    }
                });
                Value::new_enum_struct(value::EnumStruct {
                    type_id: enum_struct.type_id,
                    fields,
                    variant,
                })
            }
            Value::Dll(ptr) => Value::Dll(ptr.clone()),
            Value::DllFunc(ptr) => Value::DllFunc(ptr.clone()),
        }
    }

    fn value_to_c_value(&self, value: Value, c_type: &CType) -> CValue {
        match value {
            Value::Int(int) => {
                macro_rules! map_int {
                    ($($variant:ident),*$(,)?) => {
                        match c_type {
                            $(CType::$variant => {
                                let Ok(c_value) = TryFrom::try_from(int) else {
                                    // TODO: Inne-native panic or error instead of compiler crash
                                    panic!("The value '{int}' does not fit inside the C type size_t")
                                };
                                CValue::$variant(c_value)
                            },)*
                            // Rust warns about an 'unreachable else' if i64::try_from(i64) is used.
                            CType::Int64T => CValue::Int64T(int),
                            _ => unreachable!()
                        }
                    }
                }
                map_int!(Int, Uint, SizeT, UintPtrT, Int32T, Uint32T, Uint64T)
            }
            Value::Char(char) => {
                match c_type {
                    CType::Char => {
                        if !char.is_ascii() {
                            // TODO: Inne-native panic instead of compiler crash
                            panic!("The given character '{char}' must be ASCII");
                        }
                        CValue::Char(char as _)
                    }
                    CType::Uint32T => CValue::Uint32T(char as _),
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }
}
