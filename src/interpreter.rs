use crate::{
    Mir,
    ffi::{CStructType, CValue, GetFieldError},
    mir::*,
};

// TODO: Inne-native panics, so that the user actually gets a stack trace and the compiler doesn't crash.

pub mod value;

use value::{Dll, DllFunc, DllFuncCallError, Int, Value, ValueOrPtr};

const NOTHING: ValueOrPtr = ValueOrPtr::NOTHING;

use std::{
    io::{Stdout, Write as _, stdout},
    mem::discriminant,
};

pub struct Interpreter<'ir> {
    types: &'ir [TypeInfo],
    funcs: &'ir [Func],
    stack: Vec<ValueOrPtr>,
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
        _self.call_func(FuncId(start_func_id), &[], return_index);
        debug_assert!(
            _self.stack[return_index].is_nothing(),
            "%start returned {:?}, expected Nothing",
            _self.stack[return_index]
        );
    }

    /// Assumes that the stack frame is set to the given ID's frame.    
    fn get_local_or_ptr(&self, id: LocalId) -> &ValueOrPtr {
        debug_assert_ne!(id, LocalId::RETURN_VALUE);
        &self.stack[self.frame_start + id.get()]
    }

    /// Assumes that the stack frame is set to the given ID's frame.    
    fn get_local(&self, id: LocalId) -> &Value {
        match self.get_local_or_ptr(id) {
            ValueOrPtr::Value(value) => value,
            _ => unreachable!(),
        }
    }

    fn get_string(&self, id: LocalId) -> String {
        let Value::List {
            ptr,
            is_string: true,
        } = self.get_local(id)
        else {
            unreachable!()
        };
        ptr.borrow()
            .iter()
            .map(|value| match value {
                Value::Char(char) => char,
                _ => unreachable!(),
            })
            .collect()
    }

    /// Assumes that the stack frame is set to the given ID's frame.
    /// Assumes that if `id` is [LocalId::RETURN_VALUE], that it is only written to, not read.
    fn get_local_or_ptr_mut(&mut self, id: LocalId) -> &mut ValueOrPtr {
        debug_assert_ne!(id, LocalId::RETURN_VALUE);
        &mut self.stack[self.frame_start + id.get()]
    }

    /// Assumes that the stack frame is set to the given ID's frame.
    fn set_local(&mut self, id: LocalId, value: impl Into<ValueOrPtr>) {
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
                } => match self.get_local(*cond) {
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
        let value_or_ptr: ValueOrPtr = match &stmt.op {
            Op::Assign { target, value } => {
                let value = self.get_local(*value).clone();
                // TODO: out-of-bounds checks
                match self.get_local_or_ptr(*target) {
                    &ValueOrPtr::Ptr(abs_id) => self.stack[abs_id] = value.into(),
                    ValueOrPtr::FieldPtr { ptr, field_index } => {
                        ptr.borrow_mut().fields[*field_index] = value;
                    }
                    ValueOrPtr::ListIndexPtr { ptr, index } => ptr.borrow_mut()[*index] = value,
                    ValueOrPtr::MapValuePtr { ptr, key } => {
                        ptr.borrow_mut().insert(key.clone(), value);
                    }
                    _ => unreachable!(),
                };
                NOTHING
            }
            Op::AssignToGlobal { target, value } => {
                let value = self.get_local(*value).clone();
                debug_assert!(self.frame_start > target.get());
                self.stack[target.get()] = value.into();
                NOTHING
            }
            Op::Add(binary) => self.int_op(*binary, |l, r| l + r),
            Op::Sub(binary) => self.int_op(*binary, |l, r| l - r),
            Op::Mul(binary) => self.int_op(*binary, |l, r| l * r),
            Op::Div(binary) => self.int_op(*binary, |l, r| l / r),
            Op::Mod(binary) => self.int_op(*binary, |l, r| l % r),
            Op::Lt(binary) => self.cmp_op(*binary, |l, r| l < r),
            Op::Leq(binary) => self.cmp_op(*binary, |l, r| l <= r),
            Op::Gt(binary) => self.cmp_op(*binary, |l, r| l > r),
            Op::Geq(binary) => self.cmp_op(*binary, |l, r| l >= r),
            Op::Eq(Binary { left, right }) => {
                let left = self.get_local(*left);
                let right = self.get_local(*right);
                debug_assert_eq!(discriminant(left), discriminant(right));
                Value::Bool(left == right).into()
            }
            Op::Neq(Binary { left, right }) => {
                let left = self.get_local(*left);
                let right = self.get_local(*right);
                debug_assert_eq!(discriminant(left), discriminant(right));
                Value::Bool(left != right).into()
            }
            Op::And(Binary { left, right }) => {
                match (self.get_local(*left), self.get_local(*right)) {
                    (&Value::Bool(left), &Value::Bool(right)) => Value::Bool(left && right).into(),
                    _ => unreachable!(),
                }
            }
            Op::Or(Binary { left, right }) => {
                match (self.get_local(*left), self.get_local(*right)) {
                    (&Value::Bool(left), &Value::Bool(right)) => Value::Bool(left || right).into(),
                    _ => unreachable!(),
                }
            }
            Op::Neg(value) => match self.get_local(*value) {
                Value::Int(int) => Value::Int(-int).into(),
                _ => unreachable!(),
            },
            Op::Not(value) => match self.get_local(*value) {
                Value::Bool(bool) => Value::Bool(!bool).into(),
                _ => unreachable!(),
            },
            Op::Constant(value) => Value::from(value.clone()).into(),
            Op::Call { func_id, args } => {
                self.call_func(*func_id, args, self.frame_start + stmt.local_id.get());
                return; // The value is already on the stack.
            }
            Op::Print { args } => {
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
                    self.write_value_or_ptr(&mut writer, self.get_local_or_ptr(*arg_id))
                        .unwrap();
                }
                std::fmt::Write::write_str(&mut writer, "\n").unwrap();
                NOTHING
            }
            Op::Len(collection) => Value::Int(
                match self.get_local(*collection) {
                    Value::List { ptr, is_string: _ } => ptr.borrow().len(),
                    Value::Map(ptr) => ptr.borrow().len(),
                    _ => unreachable!(),
                }
                .try_into()
                .unwrap(),
            )
            .into(),
            Op::Contains { collection, key } => {
                let key = self.get_local(*key);
                Value::Bool(match self.get_local(*collection) {
                    Value::List { ptr, is_string: _ } => ptr.borrow().contains(key),
                    Value::Map(ptr) => ptr.borrow().contains_key(key),
                    _ => unreachable!(),
                })
                .into()
            }
            Op::Push { list, value } => {
                let value = self.get_local(*value).clone();
                match self.get_local(*list) {
                    Value::List { ptr, is_string: _ } => ptr.borrow_mut().push(value),
                    _ => unreachable!(),
                }
                NOTHING
            }
            Op::RemoveAt { list, index } => {
                let index = match self.get_local(*index).clone() {
                    Value::Int(int) => int,
                    _ => unreachable!(),
                };
                match self.deref_ptr(*list) {
                    Value::List { ptr, is_string: _ } => {
                        let mut list = ptr.borrow_mut();
                        if index < 0 || index > list.len() as i64 {
                            todo!("overflow check")
                        }
                        list.remove(index as _).into()
                    }
                    _ => unreachable!(),
                }
            }
            Op::Format { args } => {
                let mut out = String::new();
                for local_id in args {
                    let value_or_ptr = self.get_local_or_ptr(*local_id);
                    self.write_value_or_ptr(&mut out, value_or_ptr).unwrap();
                }
                Value::new_string(out.chars()).into()
            }
            Op::Range { start, end } => match (self.get_local(*start), self.get_local(*end)) {
                (&Value::Int(start), &Value::Int(end)) => Value::Range { start, end }.into(),
                _ => unreachable!(),
            },
            // TODO: this should (deep)copy the original list/map, because shooting yourself
            // in the foot by modifying the original collection is way too easy
            Op::IntoIter(iter) => match self.get_local(*iter) {
                &Value::Range { start, end } => Value::Range { start, end }.into(),
                Value::List { ptr, is_string: _ } => ValueOrPtr::ListIter {
                    ptr: ptr.clone(),
                    index: 0,
                },
                Value::Map(ptr) => {
                    ValueOrPtr::MapIter(value::MapIter(value::Map::into_keys(ptr.borrow().clone())))
                }
                _ => unreachable!(),
            },
            Op::Next { target, iter } => {
                let is_not_empty = match self.get_local_or_ptr_mut(*iter) {
                    ValueOrPtr::Value(Value::Range { start, end }) => {
                        let is_not_empty = *start < *end;
                        if is_not_empty {
                            let value = *start;
                            *start += 1;
                            self.set_local(*target, Value::Int(value));
                        }
                        is_not_empty
                    }
                    ValueOrPtr::ListIter { ptr, index } => {
                        let is_not_empty = *index < ptr.borrow().len();
                        if is_not_empty {
                            let value = ptr.borrow()[*index].clone();
                            *index += 1;
                            self.set_local(*target, value);
                        }
                        is_not_empty
                    }
                    ValueOrPtr::MapIter(iter) => {
                        let maybe_key = iter.0.next();
                        let is_not_empty = maybe_key.is_some();
                        if let Some(key) = maybe_key {
                            self.set_local(*target, key);
                        }
                        is_not_empty
                    }
                    _ => unreachable!(),
                };
                Value::Bool(is_not_empty).into()
            }
            Op::List(local_ids) => Value::new_list(
                local_ids
                    .iter()
                    .map(|&local_id| self.get_local(local_id).clone()),
                false,
            )
            .into(),
            Op::Map(pairs) => Value::new_map(pairs.iter().map(|&pair| {
                (
                    self.get_local(pair.key).clone(),
                    self.get_local(pair.value).clone(),
                )
            }))
            .into(),
            Op::Index { expr, index } => match (self.get_local(*expr), self.get_local(*index)) {
                // TODO: out-of-bounds checks
                (Value::List { ptr, .. }, &Value::Int(i)) => ValueOrPtr::ListIndexPtr {
                    ptr: ptr.clone(),
                    index: i as _,
                },
                // TODO: "key not in map" check
                (Value::Map(ptr), key) => ValueOrPtr::MapValuePtr {
                    ptr: ptr.clone(),
                    key: self.deepcopy_value(key),
                },
                _ => unreachable!(),
            },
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
                        payload: payload.map(|local_id| self.get_local(local_id).clone()),
                    }),
                fields: fields
                    .iter()
                    .map(|local_id| self.get_local(*local_id).clone())
                    .collect(),
            })
            .into(),
            Op::Member { expr, field_index } => match self.get_local(*expr) {
                Value::EnumStruct(ptr) => ValueOrPtr::FieldPtr {
                    ptr: ptr.clone(),
                    field_index: *field_index,
                },
                _ => unreachable!(),
            },
            Op::IsVariant {
                expr,
                variant_index,
            } => match self.get_local(*expr) {
                Value::EnumStruct(ptr) => {
                    let value = ptr.borrow();
                    let variant = value.variant.as_ref().unwrap();
                    Value::Bool(variant.index == *variant_index).into()
                }
                _ => unreachable!(),
            },
            Op::GetPayload(expr) => match self.get_local(*expr) {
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
            Op::PointToLocal(local_id) => ValueOrPtr::Ptr(self.frame_start + local_id.get()),
            Op::PointToField {
                r#struct,
                field_index,
            } => ValueOrPtr::FieldPtr {
                ptr: match self.get_local(*r#struct) {
                    Value::EnumStruct(ptr) => ptr.clone(),
                    _ => unreachable!(),
                },
                field_index: *field_index,
            },
            Op::PointToIndex { collection, index } =>
            // TODO: check Int->usize casts and out-of-bounds
            {
                match (self.get_local(*collection), self.get_local(*index)) {
                    (Value::List { ptr, .. }, &Value::Int(index)) => ValueOrPtr::ListIndexPtr {
                        ptr: ptr.clone(),
                        index: index as usize,
                    },
                    (Value::Map(ptr), key) => ValueOrPtr::MapValuePtr {
                        ptr: ptr.clone(),
                        key: self.deepcopy_value(key),
                    },
                    _ => unreachable!(),
                }
            }
            Op::Copy(local_id) => self
                .deepcopy_value_or_ptr(self.get_local_or_ptr(*local_id))
                .into(),
            Op::Deref(local_id) => self.deref_ptr(*local_id).into(),
            Op::Global(global_id) => match &self.stack[global_id.get()] {
                ValueOrPtr::Value(value) => value.clone().into(),
                _ => unreachable!(),
            },
            Op::ProjectDir { path } => Value::new_string(path.chars()).into(),
            Op::Nothing => Value::Nothing.into(),
            Op::ToChar(local_id) => {
                let &Value::Int(int) = self.get_local(*local_id) else {
                    unreachable!()
                };
                let Ok(u32) = int.try_into() else {
                    panic!("Cannot convert out-of-bounds int '{int}' to 'char'");
                };
                let Some(char) = char::from_u32(u32) else {
                    panic!("Integer '{u32}' is not a valid char.");
                };
                Value::Char(char).into()
            }
            Op::ToInt(local_id) => {
                let &Value::Char(char) = self.get_local(*local_id) else {
                    unreachable!()
                };
                Value::Int(Int::from(char as u32)).into()
            }
            Op::ToC { value, c_type } => {
                let value = self.get_local(*value);
                Value::CValue(self.value_to_c_value(value, c_type)).into()
            }
            Op::FromC { value, c_type: _ } => {
                let Value::CValue(c_value) = self.get_local(*value) else {
                    unreachable!()
                };
                match c_value {
                    // C characters fit in u8.
                    CValue::Char(c_char) => Value::Char(char::from(*c_char as u8)),
                    CValue::Int(c_int) => Value::Int(*c_int as _),
                    CValue::Uint(c_int) => Value::Int(*c_int as _),
                    CValue::SizeT(c_int) | CValue::UintPtrT(c_int) => match Int::try_from(*c_int) {
                        Ok(int) => Value::Int(int),
                        Err(_) => panic!("C value '{value}' does not fit in an Inne int"),
                    },
                    CValue::Int8T(c_int) => Value::Int(*c_int as _),
                    CValue::Uint8T(c_int) => Value::Int(*c_int as _),
                    CValue::Int16T(c_int) => Value::Int(*c_int as _),
                    CValue::Uint16T(c_int) => Value::Int(*c_int as _),
                    CValue::Int32T(c_int) => Value::Int(*c_int as _),
                    CValue::Uint32T(c_int) => Value::Int(*c_int as _),
                    CValue::Int64T(c_int) => Value::Int(*c_int),
                    CValue::Uint64T(c_int) => match Int::try_from(*c_int) {
                        Ok(int) => Value::Int(int),
                        Err(_) => panic!("C value '{value}' does not fit in an Inne int"),
                    },
                    CValue::Void(()) => Value::Nothing,
                    CValue::Struct { .. } => unreachable!(),
                }
                .into()
            }
            Op::CGetField { value, field_index } => {
                let Value::CValue(c_value) = self.get_local(*value) else {
                    unreachable!()
                };
                let Value::Int(field_index) = self.get_local(*field_index) else {
                    unreachable!()
                };
                let Ok(field_index) = i64::try_into(*field_index) else {
                    // TODO: Inne-native panic
                    panic!("Field index '{}' is out of bounds", field_index);
                };
                match c_value.get_field(field_index) {
                    Ok(field_value) => Value::CValue(field_value).into(),
                    Err(GetFieldError::IndexOutOfBounds { num_fields }) => {
                        // TODO: Inne-native panic
                        panic!(
                            "Field index '{}' is out of bounds for type with {} fields",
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
                } = self.get_local(*fields)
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

                let path = self.get_string(*path);
                // TODO: also try without prefix and/or suffix?
                // TODO: try with numbers following suffix if an absolute or relative path
                //       is given instead of just a name (e.g. libraylib.so.6.2.0)?
                let os_specific_path = {
                    let mut path = path.clone();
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
                    path
                };
                let dll = libloading::Library::new(&os_specific_path).unwrap_or_else(|err| {
                    // TODO: error handling (maybe even give a Result to the user)
                    panic!("Failed to load DLL '{os_specific_path}': {err}")
                });
                Value::Dll(value::new_ptr(Dll { path, inner: dll })).into()
            },
            Op::DllGetFunc {
                dll,
                name,
                arg_types,
                return_type,
            } => {
                let (
                    Value::Dll(dll),
                    Value::List {
                        ptr: arg_types,
                        is_string: false,
                    },
                    Value::CType(return_type),
                ) = (
                    self.get_local(*dll),
                    self.get_local(*arg_types),
                    self.get_local(*return_type),
                )
                else {
                    unreachable!()
                };
                let name = self.get_string(*name);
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
                let (
                    Value::DllFunc(dll_func),
                    Value::List {
                        ptr: arg_list,
                        is_string: false,
                    },
                ) = (self.get_local(*dll_func), self.get_local(*arg_list))
                else {
                    unreachable!();
                };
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
        self.set_local(stmt.local_id, value_or_ptr);
    }

    fn with_stack_frame(&mut self, frame_len: usize, f: impl FnOnce(&mut Self)) {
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
        f(self);

        // Drop stack values in reverse so that objects created later are dropped first,
        // which tends to be what people expect.
        //
        // The return value at index 0 should be dropped by the caller.
        for local_id in (1..self.frame_end - self.frame_start).rev().map(LocalId) {
            self.drop_value_or_ptr(local_id);
        }
        // Pop stack frame.
        self.frame_start = prev_frame_start;
        self.frame_end = prev_frame_end;
    }

    /// `return_value_index` is the index on the stack at which to place the return value.
    fn call_func(&mut self, func_id: FuncId, args: &[LocalId], return_value_index: usize) {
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
            // Move return value.
            _self.stack[return_value_index] =
                std::mem::replace(&mut _self.stack[_self.frame_start], NOTHING);
        });
    }

    fn int_op(&self, binary: Binary, f: impl FnOnce(Int, Int) -> Int) -> ValueOrPtr {
        match (self.get_local(binary.left), self.get_local(binary.right)) {
            (Value::Int(left), Value::Int(right)) => Value::Int(f(*left, *right)).into(),
            (Value::Nothing, _) => unreachable!("Left side is 'Nothing'"),
            (_, Value::Nothing) => unreachable!("Right side is 'Nothing'"),
            _ => unreachable!(),
        }
    }

    fn cmp_op(&self, binary: Binary, f: impl FnOnce(Int, Int) -> bool) -> ValueOrPtr {
        match (self.get_local(binary.left), self.get_local(binary.right)) {
            (Value::Int(left), Value::Int(right)) => Value::Bool(f(*left, *right)).into(),
            (Value::Nothing, _) => unreachable!("Left side is 'Nothing'"),
            (_, Value::Nothing) => unreachable!("Right side is 'Nothing'"),
            _ => unreachable!(),
        }
    }

    #[must_use]
    pub fn write_value_or_ptr(
        &self,
        f: &mut impl std::fmt::Write,
        value_or_ptr: &ValueOrPtr,
    ) -> std::fmt::Result {
        self.apply_to_value(value_or_ptr, |value| self.write_value(f, value, false))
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
                    on_drop: _,
                    name,
                    field_names,
                    variant_names,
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

    fn drop_value_or_ptr(&mut self, local_id: LocalId) {
        let abs_id = self.frame_start + local_id.get();
        let value_or_ptr = &mut self.stack[abs_id];
        match value_or_ptr {
            ValueOrPtr::Value(Value::EnumStruct(ptr)) => {
                // The Rc is unwrapped, which assumes it is uniquely owned.
                // This is fine, because Inne values are always uniquely owned unless
                // there are pointers to them, and values outlives pointers to them,
                // so they should be uniquely owned when dropped.
                let enum_struct = value::Ptr::get_mut(ptr).unwrap().get_mut();
                let type_info = &self.types[enum_struct.type_id.get()];

                if let Some(func_id) = type_info.on_drop {
                    self.call_func(func_id, &[todo!()], abs_id);
                }
            }
            // Builtin types do not have 'on_drop' callbacks.
            ValueOrPtr::Value(_) => {}

            // 'on_drop' callbacks are only executed when values are dropped.
            // This is fine, because pointers to values are always dropped before values themselves.
            _ => {}
        }
        self.stack[abs_id] = NOTHING;
    }

    fn apply_to_value<T>(&self, value_or_ptr: &ValueOrPtr, func: impl FnOnce(&Value) -> T) -> T {
        match value_or_ptr {
            ValueOrPtr::Value(value) => func(value),
            ValueOrPtr::Ptr(abs_id) => match &self.stack[*abs_id] {
                ValueOrPtr::Value(value) => func(value),
                _ => unreachable!(),
            },
            // TODO: bounds checks
            ValueOrPtr::FieldPtr { ptr, field_index } => func(&ptr.borrow().fields[*field_index]),
            ValueOrPtr::ListIndexPtr { ptr, index } => func(&ptr.borrow()[*index]),
            ValueOrPtr::MapValuePtr { ptr, key } => func(&ptr.borrow()[key]),
            ValueOrPtr::ListIter { .. } | ValueOrPtr::MapIter(_) => {
                unimplemented!("Iterators should not be exposed to the end user")
            }
        }
    }

    fn deepcopy_value_or_ptr(&self, value_or_ptr: &ValueOrPtr) -> Value {
        self.apply_to_value(value_or_ptr, |value| self.deepcopy_value(value))
    }

    fn deepcopy_value(&self, value: &Value) -> Value {
        match value {
            Value::Nothing => Value::Nothing,
            Value::Int(int) => Value::Int(*int),
            Value::Bool(bool) => Value::Bool(*bool),
            Value::Char(char) => Value::Char(*char),
            Value::CValue(c_value) => Value::CValue(c_value.clone()),
            Value::CType(c_type) => Value::CType(c_type.clone()),
            Value::List { ptr, is_string } => self.deepcopy_slice(&ptr.borrow(), *is_string),
            Value::Map(map) => Value::new_map(
                (*map.borrow())
                    .iter()
                    .map(|(key, value)| (self.deepcopy_value(key), self.deepcopy_value(value))),
            ),
            Value::Range { start, end } => Value::Range {
                start: *start,
                end: *end,
            },
            Value::EnumStruct(ptr) => {
                let value = ptr.borrow();
                Value::new_enum_struct(value::EnumStruct {
                    type_id: value.type_id,
                    fields: value
                        .fields
                        .iter()
                        .map(|field| self.deepcopy_value(field))
                        .collect(),
                    variant: value.variant.as_ref().map(|variant| value::Variant {
                        index: variant.index,
                        payload: variant
                            .payload
                            .as_ref()
                            .map(|payload| self.deepcopy_value(payload)),
                    }),
                })
            }
            Value::Dll(ptr) => Value::Dll(ptr.clone()),
            Value::DllFunc(ptr) => Value::DllFunc(ptr.clone()),
        }
    }

    fn deepcopy_slice(&self, slice: &[Value], is_string: bool) -> Value {
        Value::new_list(
            slice.iter().map(|element| self.deepcopy_value(element)),
            is_string,
        )
    }

    fn deref_ptr(&self, local_id: LocalId) -> Value {
        let value_or_ptr = self.get_local_or_ptr(local_id);
        debug_assert!(!matches!(value_or_ptr, ValueOrPtr::Value(_)));
        self.apply_to_value(value_or_ptr, Value::clone)
    }

    fn value_to_c_value(&self, value: &Value, c_type: &CType) -> CValue {
        match value {
            &Value::Int(int) => {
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
                        CValue::Char(*char as _)
                    }
                    CType::Uint32T => CValue::Uint32T(*char as _),
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }
}
