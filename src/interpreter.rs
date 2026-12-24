use crate::{Mir, mir::*};

pub mod value;

use value::{CValue, Int, Value, ValueOrPtr};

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
            &Op::Assign { target, value } => {
                let value = self.get_local(value).clone();
                // TODO: out-of-bounds checks
                match self.get_local_or_ptr(target) {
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
            &Op::AssignToGlobal { target, value } => {
                let value = self.get_local(value).clone();
                debug_assert!(self.frame_start > target.get());
                self.stack[target.get()] = value.into();
                NOTHING
            }
            &Op::Add(binary) => self.int_op(binary, |l, r| l + r),
            &Op::Sub(binary) => self.int_op(binary, |l, r| l - r),
            &Op::Mul(binary) => self.int_op(binary, |l, r| l * r),
            &Op::Div(binary) => self.int_op(binary, |l, r| l / r),
            &Op::Mod(binary) => self.int_op(binary, |l, r| l % r),
            &Op::Lt(binary) => self.cmp_op(binary, |l, r| l < r),
            &Op::Leq(binary) => self.cmp_op(binary, |l, r| l <= r),
            &Op::Gt(binary) => self.cmp_op(binary, |l, r| l > r),
            &Op::Geq(binary) => self.cmp_op(binary, |l, r| l >= r),
            &Op::Eq(Binary { left, right }) => {
                let left = self.get_local(left);
                let right = self.get_local(right);
                debug_assert_eq!(discriminant(left), discriminant(right));
                Value::Bool(left == right).into()
            }
            &Op::Neq(Binary { left, right }) => {
                let left = self.get_local(left);
                let right = self.get_local(right);
                debug_assert_eq!(discriminant(left), discriminant(right));
                Value::Bool(left != right).into()
            }
            &Op::And(Binary { left, right }) => {
                match (self.get_local(left), self.get_local(right)) {
                    (&Value::Bool(left), &Value::Bool(right)) => Value::Bool(left && right).into(),
                    _ => unreachable!(),
                }
            }
            &Op::Or(Binary { left, right }) => {
                match (self.get_local(left), self.get_local(right)) {
                    (&Value::Bool(left), &Value::Bool(right)) => Value::Bool(left || right).into(),
                    _ => unreachable!(),
                }
            }
            &Op::Neg(value) => match self.get_local(value) {
                Value::Int(int) => Value::Int(-int).into(),
                _ => unreachable!(),
            },
            &Op::Not(value) => match self.get_local(value) {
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
            &Op::Range { start, end } => match (self.get_local(start), self.get_local(end)) {
                (&Value::Int(start), &Value::Int(end)) => Value::Range { start, end }.into(),
                _ => unreachable!(),
            },
            // TODO: this should (deep)copy the original list/map, because shooting yourself
            // in the foot by modifying the original collection is way too easy
            &Op::IntoIter(iter) => match self.get_local(iter) {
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
            &Op::Next { target, iter } => {
                let is_not_empty = match self.get_local_or_ptr_mut(iter) {
                    ValueOrPtr::Value(Value::Range { start, end }) => {
                        let is_not_empty = *start < *end;
                        if is_not_empty {
                            let value = *start;
                            *start += 1;
                            self.set_local(target, Value::Int(value));
                        }
                        is_not_empty
                    }
                    ValueOrPtr::ListIter { ptr, index } => {
                        let is_not_empty = *index < ptr.borrow().len();
                        if is_not_empty {
                            let value = ptr.borrow()[*index].clone();
                            *index += 1;
                            self.set_local(target, value);
                        }
                        is_not_empty
                    }
                    ValueOrPtr::MapIter(iter) => {
                        let maybe_key = iter.0.next();
                        let is_not_empty = maybe_key.is_some();
                        if let Some(key) = maybe_key {
                            self.set_local(target, key);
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
            &Op::Index { expr, index } => match (self.get_local(expr), self.get_local(index)) {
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
            Op::Type {
                type_id,
                variant,
                fields,
            } => Value::new_type(value::Type {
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
                Value::Type(ptr) => ValueOrPtr::FieldPtr {
                    ptr: ptr.clone(),
                    field_index: *field_index,
                },
                _ => unreachable!(),
            },
            Op::IsVariant {
                expr,
                variant_index,
            } => match self.get_local(*expr) {
                Value::Type(ptr) => {
                    let value = ptr.borrow();
                    let variant = value.variant.as_ref().unwrap();
                    Value::Bool(variant.index == *variant_index).into()
                }
                _ => unreachable!(),
            },
            Op::GetPayload(expr) => match self.get_local(*expr) {
                Value::Type(ptr) => ptr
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
                    Value::Type(ptr) => ptr.clone(),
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
            Op::ToC { value, c_type } => {
                let value = self.get_local(*value);
                Value::CValue(self.value_to_c_value(value, *c_type)).into()
            }
            Op::FromC {
                value,
                c_type: expected_c_type,
            } => {
                let Value::CValue(CValue { value, c_type }) = self.get_local(*value) else {
                    unreachable!()
                };
                debug_assert_eq!(c_type, expected_c_type);
                match c_type.to_inne_type() {
                    Type::Char => {
                        // C characters fit in u8.
                        Value::Char(char::from(u8::try_from(*value).unwrap()))
                    }
                    Type::Int => {
                        if c_type.is_signed() {
                            // Casting 'value as _' is necessary to interpret the sign of value
                            // correctly. This is not the case for unsigned types, since C values
                            // are stored as an unsigned type (u64).
                            Value::Int(*value as _)
                        } else {
                            match Int::try_from(*value) {
                                Ok(int) => Value::Int(int),
                                Err(_) => panic!("C value '{value}' does not fit in an Inne int"),
                            }
                        }
                    }
                    _ => unreachable!(),
                }
                .into()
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
        // Pop stack frame.
        self.frame_start = prev_frame_start;
        self.frame_end = prev_frame_end;
        self.stack[self.frame_end..]
            .iter_mut()
            .for_each(|item| *item = NOTHING);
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
            Value::CValue(CValue { value, c_type }) => write!(f, "({c_type}){value}"),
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
            Value::Type(ptr) => {
                let value = ptr.borrow();
                let TypeInfo {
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
            Value::CValue(CValue { value, c_type }) => Value::CValue(CValue {
                value: *value,
                c_type: *c_type,
            }),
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
            Value::Type(ptr) => {
                let value = ptr.borrow();
                Value::new_type(value::Type {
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

    fn value_to_c_value(&self, value: &Value, c_type: CType) -> CValue {
        let value = match value {
            &Value::Int(int) => {
                let is_ok = match c_type {
                    // Unsigned integers
                    CType::Uint => std::ffi::c_uint::try_from(int).is_ok(),
                    CType::Uint32T => u32::try_from(int).is_ok(),
                    CType::Uint64T => u64::try_from(int).is_ok(),
                    CType::SizeT => usize::try_from(int).is_ok(),

                    // Signed integers
                    CType::Int => std::ffi::c_int::try_from(int).is_ok(),
                    CType::Int32T => i32::try_from(int).is_ok(),
                    CType::Int64T => i64::try_from(int).is_ok(),

                    _ => unreachable!(),
                };
                if !is_ok {
                    // TODO: Inne-native panic instead of compiler crash
                    panic!("The value '{int}' does not fit inside the C type size_t")
                }
                int as _
            }
            Value::Char(char) => {
                debug_assert_eq!(c_type, CType::Char);
                if !char.is_ascii() {
                    // TODO: Inne-native panic instead of compiler crash
                    panic!("The given character '{char}' must be ASCII");
                }
                *char as _
            }
            _ => unreachable!(),
        };
        CValue { value, c_type }
    }
}
