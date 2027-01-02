use std::{collections::HashMap, ops::Deref};

pub use crate::hir::{
    Assign, AssignOp, Binary, BinaryOp, Block, Builtin, CType, Call, Choice, EmptyList, EmptyMap,
    EnumStruct, EnumStructLiteral, Expr, Field, FieldLiteral, For, FormatString, Func, FuncBody,
    FuncId, FuncSignature, GenericId, Global, GlobalId, GlobalValue, Hir, If, Index, List, Loop,
    Map, Match, MatchArm, Member, Name, Pair, Param, Pattern, Range, SpannedExpr, Stmt, Type,
    TypeId, Unary, UnaryOp, VarDef, VarId, Variant, VariantLiteral, While,
};

use crate::{Context, Error, Errors, Span, Spanned, SymbolId, hir, mir};

// TODO: detect an EnumStruct being created in its own on_drop function (which causes infinite recursion)
// TODO: detect an EnumStruct being copied in its own copy_func function (which causes infinite recursion)
// TODO: error when the reference argument is modified in a copy_func function

mod display;
mod generic;

use display::Display;
use generic::*;

/// Type-checked high-level intermediate representation.
/// Contains type annotations for all function and variable definitions.
#[derive(Clone)]
pub struct TypedHir {
    pub funcs: Vec<Func>,
    pub types: Vec<EnumStruct>,
    pub globals: Vec<Global>,
    pub dependency_start_funcs: Vec<mir::Func>,
    pub main_func_id: FuncId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ownership {
    /// An argument passed by reference.
    ArgRef,
    /// An assignable value.
    Assignable,
    /// A non-reference value or a copy of a value.
    Owned,
    /// Anything goes.
    Ignored,
}

use Ownership::*;

pub fn construct_typed_hir(ctx: &Context, mut hir: Hir) -> (Option<TypedHir>, Vec<Error>) {
    ctx.with(|| {
        let errors = {
            // Workaround to make the Rust compiler understand that no component of function
            // is actually borrowed mutably and immutably at the same time.
            let (func_signatures, func_bodies): (Vec<_>, Vec<_>) = hir
                .funcs
                .iter_mut()
                .map(|func| func.into_parts_mut())
                .unzip();
            let mut checker = TypeChecker {
                errors: Errors::new(),
                func_signatures: &func_signatures,
                types: &hir.types,
                globals: Vec::new(),
                current_func_signature: None,
                current_generics: &[],
                current_vars: Vec::new(),
            };
            for signature in &func_signatures {
                checker.check_func_signature(signature);
            }
            checker.check_types();
            for global in &mut hir.globals {
                match &mut global.value {
                    hir::GlobalValue::Normal(value) => {
                        global.r#type = checker.check_expr(value, Owned);
                    }
                    hir::GlobalValue::Compiled => {
                        debug_assert!(
                            global.r#type != Type::Nothing && global.r#type != Type::UNKNOWN,
                            "Compiled globals should have their types set"
                        );
                    }
                }
                checker.globals.push(&global.r#type);
            }
            for (func_signature, func_body) in std::iter::zip(&func_signatures, func_bodies) {
                let stmts = match func_body {
                    FuncBody::Normal(stmts) => stmts,
                    // Already compiled, does not require checking.
                    FuncBody::Compiled(_) => continue,
                };
                debug_assert!(checker.current_vars.is_empty());
                checker
                    .current_vars
                    .extend((0..func_signature.num_locals).map(|_| Type::Nothing));
                for param in func_signature.params {
                    checker.current_vars[param.var_id.get()] = param.r#type.0.clone();
                }
                checker.with_func_signature(func_signature, |checker| {
                    checker.check_stmts(stmts);
                });
                debug_assert!(
                    !checker.errors.is_empty()
                        || checker
                            .current_vars
                            .iter()
                            .all(|var_type| { *var_type != Type::UNKNOWN })
                );
                checker.current_vars.clear();
            }
            checker.errors
        };
        let errors = errors.into_inner();
        (
            errors.is_empty().then_some(TypedHir {
                funcs: hir.funcs,
                types: hir.types,
                globals: hir.globals,
                dependency_start_funcs: hir.dependency_start_funcs,
                main_func_id: hir.main_func_id,
            }),
            errors,
        )
    })
}

struct TypeChecker<'hir> {
    // --- Outputs ---
    errors: Errors,

    // --- Inputs ---
    func_signatures: &'hir [FuncSignature<'hir>],
    types: &'hir [EnumStruct],

    // --- Globals ---
    // Gradually filled as globals are type-checked.
    // Full before functions are checked.
    globals: Vec<&'hir Type>,

    // --- For the current function ---
    current_func_signature: Option<&'hir FuncSignature<'hir>>,
    current_generics: &'hir [Name],
    current_vars: Vec<Type>,
}

impl<'hir> TypeChecker<'hir> {
    fn check_func_signature(&mut self, func: &'hir FuncSignature<'hir>) {
        self.with_func_signature(func, |_self| {
            let FuncSignature {
                name: _,
                generics,
                params,
                return_type,
                num_locals: _,
            } = *func;
            let mut ambiguous_generics = vec![true; generics.len()];
            for param in params {
                _self.check_type(&param.r#type);
                foreach_generic(&param.r#type.0, &mut |generic_id| {
                    // A generic that is used by a parameter is unambiguous because the passed argument determines its type.
                    ambiguous_generics[generic_id.get()] = false;
                });
            }
            foreach_generic(&return_type.0, &mut |generic_id| {
                if ambiguous_generics[generic_id.get()] {
                    _self.errors.add(
                        format!(
                            "Generic type '{}' is ambiguous. Generics in the return type of a function must also be used by a parameter",
                            generics[generic_id.get()].0,
                        ),
                        return_type.1,
                    )
                }
            });
        });
    }

    /// Checks the type definitions in the HIR.
    fn check_types(&mut self) {
        for EnumStruct {
            on_drop,
            copy_func,
            id: type_id,
            source_id: _,
            name,
            generics,
            fields,
            variants,
        } in self.types
        {
            self.with_generics(generics, |_self| {
                if let Some(on_drop) = on_drop {
                    _self.check_on_drop_func(*on_drop, *type_id, *name, generics.len());
                }
                if let Some(copy_func) = copy_func {
                    _self.check_copy_func(*copy_func, *type_id, *name, generics.len());
                }
                for field in fields {
                    _self.check_type(&field.r#type);
                }
                for variant in variants {
                    if let Some(payload) = &variant.payload {
                        _self.check_type(payload);
                    }
                }
            });
        }
    }

    fn check_stmt(&mut self, stmt: &mut Stmt) {
        match stmt {
            Stmt::VarDef(VarDef { id, name: _, value }) => {
                let r#type = self.check_expr(value, Owned);
                self.current_vars[id.get()] = r#type;
            }
            Stmt::Expr(expr) => {
                self.check_expr(expr, Ignored);
            }
            Stmt::Assign(Assign {
                op: (op, op_span),
                target,
                value,
            }) => {
                let target_type = self.check_expr(target, Assignable);
                let value_type = self.check_expr(value, Owned);
                if not_equal(&target_type, &value_type) {
                    self.errors.add(
                        format!(
                            "Expected a value of type '{}', but found a value of type '{}'",
                            self.display(&target_type),
                            self.display(&value_type)
                        ),
                        value.1,
                    );
                }
                use AssignOp::*;
                match op {
                    Assign => {}
                    Add | Sub | Mul | Div | Mod => {
                        if not_equal(&target_type, &Type::Int) {
                            // TODO: simplify error message (also in Binary)
                            let message = format!(
                                "Cannot apply arithmetic operator to values of type '{}'",
                                self.display(&target_type)
                            );
                            self.errors.add(message, *op_span);
                        }
                    }
                }
            }
            Stmt::If(If { choices, r#else }) => {
                for Choice { cond, then } in choices {
                    let cond_type = self.check_expr(cond, Owned);
                    if not_equal(&cond_type, &Type::Bool) {
                        let message = format!(
                            "If-conditions must be booleans ('bool'). Found '{}'",
                            self.display(&cond_type)
                        );
                        self.errors.add(message, cond.1)
                    }
                    self.check_stmts(then);
                }
                if let Some(r#else) = r#else {
                    self.check_stmts(r#else);
                }
            }
            Stmt::Match(Match { expr, arms }) => {
                // TODO: support matching by ref (payload becomes a ref)
                // Example:
                // var option = Option:Some(true)
                // match option {
                //     Some(ref value) { value = false }
                //     None {}
                // }
                // print(option) // Option:Some(false)

                let expr_type = self.check_expr(expr, Owned);
                let Type::Named { id, generics } = &expr_type else {
                    // TODO: allow matching on more types like int, string, char, list, etc
                    self.errors.add(
                        format!(
                            "The value used for matching must be of a user-defined type. Found '{}'",
                            self.display(&expr_type)
                        ),
                        expr.1,
                    );
                    return;
                };
                let type_def = &self.types[id.get()];
                let mut used_variants = vec![None; type_def.variants.len()];
                for arm in arms {
                    self.check_match_arm(arm, &mut used_variants, generics, type_def);
                }
                if let Some(unused_index) = used_variants.iter().position(|used| used.is_none()) {
                    self.errors.add(
                        format!(
                            "All variants must be matched, but '{}' is missing",
                            type_def.variants[unused_index].name.0
                        ),
                        expr.1,
                    );
                }
            }
            Stmt::For(For {
                var_id,
                var: _,
                iter,
                body,
            }) => {
                let iter_type = self.check_expr(iter, Owned);
                let var_type = match iter_type {
                    Type::Range => Type::Int,
                    Type::List(elem_type) => *elem_type,
                    Type::Map { key, value: _ } => *key,
                    _ => {
                        // TODO: add "Did you mean to use a range?" as context if iter_type==Type::Int
                        self.errors.add(
                            format!("Cannot iterate over type '{}'", self.display(&iter_type)),
                            iter.1,
                        );
                        Type::UNKNOWN
                    }
                };
                self.current_vars[var_id.get()] = var_type;
                self.check_stmts(body);
            }
            Stmt::While(While { cond, body }) => {
                let cond_type = self.check_expr(cond, Owned);
                if not_equal(&cond_type, &Type::Bool) {
                    let message = format!(
                        "While-conditions must be booleans ('bool'), but found '{}'",
                        self.display(&cond_type)
                    );
                    self.errors.add(message, cond.1)
                }
                self.check_stmts(body);
            }
            Stmt::Loop(Loop { body }) => {
                self.check_stmts(body);
            }
            Stmt::Break(_) => {}
            Stmt::Continue(_) => {}
            Stmt::Return((value, span)) => {
                let value_type = value
                    .as_mut()
                    .map(|value| self.check_expr(value, Owned))
                    .unwrap_or(Type::Nothing);
                let expected_return_type = &self.current_func_signature.unwrap().return_type.0;
                if not_equal(&value_type, expected_return_type) {
                    // TODO: add function return type span as context
                    self.errors.add(
                        format!(
                            "Expected return type '{}', but found '{}'",
                            self.display(expected_return_type),
                            self.display(&value_type)
                        ),
                        value.as_ref().map(|(_, span)| *span).unwrap_or(*span),
                    );
                }
            }
        }
    }

    fn check_match_arm(
        &mut self,
        arm: &mut MatchArm,
        used_variants: &mut [Option<Span>],
        generics: &Vec<Type>,
        type_def: &EnumStruct,
    ) {
        let variants = &type_def.variants;
        let MatchArm { pattern, body } = arm;
        match pattern {
            Pattern::Variant {
                variant_index,
                name,
                payload,
            } => match variants.iter().position(|variant| variant.name.0 == name.0) {
                Some(index) => {
                    *variant_index = index;
                    if let Some(prev_match_span) = used_variants[index] {
                        self.errors.add_with_context(
                            format!("The variant '{}' was already matched", name.0),
                            name.1,
                            "Previously matched here:",
                            prev_match_span,
                        );
                    }
                    used_variants[index] = Some(name.1);
                    match payload {
                        Some((var_id, payload_name)) => {
                            self.current_vars[var_id.get()] = match variants[index]
                                .payload
                                .as_ref()
                                .map(|(r#type, _)| r#type.with_generics(generics))
                            {
                                Some(r#type) => r#type,
                                None => {
                                    self.errors.add(
                                        format!("The variant '{}' does not have a payload", name.0),
                                        payload_name.1,
                                    );
                                    Type::UNKNOWN
                                }
                            }
                        }
                        None => {
                            if variants[index].payload.is_some() {
                                self.errors.add(
                                            format!(
                                                "The variant '{}' has a payload. Suggestion: use '{}(payload)'",
                                                name.0, name.0
                                            ),
                                            name.1,
                                        );
                            }
                        }
                    }
                }
                None => {
                    self.errors.add(
                        format!(
                            "The type '{}' does not have a variant named '{}'",
                            type_def.name.0, name.0
                        ),
                        name.1,
                    );
                }
            },
        }
        self.check_stmts(body);
    }

    fn check_stmts(&mut self, stmts: &mut [Stmt]) {
        for stmt in stmts {
            self.check_stmt(stmt);
        }
    }

    /// Returns `Type::UNKNOWN` if `expr`'s type does not match the `required_ownership`.
    /// May change `expr` to `Expr::Ref` or `Expr::Deref` if its ownership can be coerced.
    fn check_expr(
        &mut self,
        (expr, span): &mut SpannedExpr,
        required_ownership: Ownership,
    ) -> Type {
        let mut is_ref = false;
        let r#type = match expr {
            Expr::Binary(binary) => self.check_binary((binary, *span)),
            Expr::Unary(unary) => self.check_unary((unary, *span)),
            Expr::Call(call) => self.check_call((call, *span)),
            Expr::EmptyList(EmptyList { element_type }) => {
                self.check_type(element_type);
                Type::List(Box::new(element_type.0.clone()))
            }
            Expr::List(list) => self.check_list((list, *span)),
            Expr::EmptyMap(EmptyMap {
                key_type,
                value_type,
            }) => {
                self.check_type(key_type);
                self.check_type(value_type);
                Type::Map {
                    key: Box::new(key_type.0.clone()),
                    value: Box::new(value_type.0.clone()),
                }
            }
            Expr::Map(map) => self.check_map((map, *span)),
            Expr::Index(index) => {
                is_ref = true;
                self.check_index((index, *span))
            }
            Expr::Member(member) => {
                is_ref = true;
                self.check_member((member, *span))
            }
            Expr::Var(var) => {
                is_ref = true;
                self.current_vars[var.id.get()].clone()
            }
            Expr::Global(id) => self.globals[id.get()].clone(),
            Expr::Int(_) => Type::Int,
            Expr::Bool(_) => Type::Bool,
            Expr::String(_) => Type::string(),
            Expr::Char(_) => Type::Char,
            Expr::Range(Range { start, end }) => {
                let start_type = self.check_expr(start, Owned);
                let end_type = self.check_expr(end, Owned);
                if not_equal(&start_type, &Type::Int) {
                    self.errors.add(
                        format!(
                            "The start of a range must be an 'int', but found '{}'",
                            self.display(&start_type)
                        ),
                        start.1,
                    );
                }
                if not_equal(&end_type, &Type::Int) {
                    self.errors.add(
                        format!(
                            "The end of a range must be an 'int', but found '{}'",
                            self.display(&start_type)
                        ),
                        start.1,
                    );
                }
                Type::Range
            }
            Expr::EnumStructLiteral(EnumStructLiteral {
                type_id,
                name: _,
                variant,
                fields,
            }) => {
                let type_def = &self.types[type_id.get()];
                let mut generic_constraints = HashMap::new();
                // NOTE: this assumes that the field and struct field have been matched in HIR
                //       (which may not be true if error recovery is used)
                for (field, struct_field) in std::iter::zip(fields, &type_def.fields) {
                    let field_type = self.check_expr(&mut field.value, Owned);
                    if does_not_conform_to(&field_type, &struct_field.r#type.0) {
                        self.errors.add(
                            format!(
                                "The field '{}' has type '{}', but the provided value has type '{}'",
                                struct_field.name.0,
                                self.display_with_generics(&struct_field.r#type.0, &type_def.generics),
                                self.display(&field_type),
                            ),
                            field.value.1,
                        );
                    } else if !type_def.generics.is_empty() {
                        extract_generic_constraints(
                            &field_type,
                            field.value.1,
                            &struct_field.r#type.0,
                            struct_field.name.1,
                            &mut generic_constraints,
                        );
                    }
                }
                if let Some(variant) = variant {
                    let expected_payload_type = type_def.variants[variant.index].payload.as_ref();
                    let payload_type = variant
                        .payload
                        .as_mut()
                        .map(|payload| (self.check_expr(payload, Owned), payload.1));
                    let mut generic_constraints = HashMap::new();
                    match (expected_payload_type, payload_type) {
                        (Some((expected, expected_span)), Some((found, found_span))) => {
                            if does_not_conform_to(&found, expected) {
                                self.errors.add(
                                    format!(
                                        "Expected '{}' as payload type, but found '{}'",
                                        self.display_with_generics(&expected, &type_def.generics),
                                        self.display(&found)
                                    ),
                                    found_span,
                                );
                            } else if !type_def.generics.is_empty() {
                                extract_generic_constraints(
                                    &found,
                                    found_span,
                                    expected,
                                    *expected_span,
                                    &mut generic_constraints,
                                );
                            }
                        }
                        (Some((expected, _)), None) => {
                            self.errors.add(
                                format!(
                                    "This variant requires a payload of type '{}'",
                                    self.display_with_generics(&expected, &type_def.generics)
                                ),
                                *span,
                            );
                        }
                        (None, Some((_, payload_span))) => {
                            self.errors
                                .add("This variant does not expect a payload", payload_span);
                        }
                        (None, None) => {} // OK
                    }
                }
                let resolved = self.resolve_generic_constraints(
                    generic_constraints,
                    &type_def.generics,
                    type_def.name,
                    "field or variant",
                    "type",
                );
                Type::Named {
                    id: *type_id,
                    generics: resolved,
                }
            }
            Expr::FormatString(FormatString {
                segments,
                end_text: _,
            }) => {
                for (_, expr) in segments {
                    let _ = self.check_expr(expr, Owned);
                }
                Type::string()
            }
            Expr::Builtin(builtin) => self.check_builtin((builtin, *span)),
            Expr::Unknown => Type::UNKNOWN,
        };
        if required_ownership == ArgRef && !is_ref {
            self.errors.add(
                "Expected a reference as argument, but this cannot be converted into one. Define it as a separate variable to fix this",
                *span,
            );
        }
        if required_ownership == Assignable && !is_ref {
            self.errors.add(
                "The left side of an assignment must be a variable, list or map element, or struct field",
                *span,
            );
        }
        r#type
    }

    fn check_binary(&mut self, (binary, span): Spanned<&mut Binary>) -> Type {
        let left_type = self.check_expr(&mut binary.left, Owned);
        let right_type = self.check_expr(&mut binary.right, Owned);
        let or_type = left_type.or(&right_type); // Known if either one is known

        if not_equal(&left_type, &right_type) {
            self.errors.add(
                format!(
                    "Both sides must have the same type, but left is '{}' and right is '{}'",
                    self.display(&left_type),
                    self.display(&right_type)
                ),
                span,
            );
        }
        use BinaryOp::*;
        match binary.op.0 {
            Add | Sub | Div | Mul | Mod => {
                if not_equal(or_type, &Type::Int) {
                    self.errors.add(
                        format!(
                            "Cannot apply arithmetic operator to value of type '{}'",
                            self.display(&or_type)
                        ),
                        binary.op.1,
                    );
                }
                or_type.clone()
            }
            Lt | Leq | Gt | Geq => {
                if not_equal(or_type, &Type::Int) {
                    self.errors.add(
                        format!(
                            "Cannot apply comparison operator to value of type '{}'",
                            self.display(&or_type)
                        ),
                        binary.op.1,
                    );
                }
                Type::Bool
            }
            And | Or => {
                if not_equal(or_type, &Type::Bool) {
                    self.errors.add(
                        format!(
                            "Cannot apply boolean operator to value of type '{}'",
                            self.display(&or_type)
                        ),
                        binary.op.1,
                    );
                }
                Type::Bool
            }
            Eq | NotEq => Type::Bool,
        }
    }

    fn check_unary(&mut self, (unary, span): Spanned<&mut Unary>) -> Type {
        let expr_type = self.check_expr(&mut unary.expr, Owned);
        match unary.op.0 {
            UnaryOp::Neg => {
                if not_equal(&expr_type, &Type::Int) {
                    self.errors.add(
                        format!(
                            "Only integers can be negated. Cannot negate '{}'",
                            self.display(&expr_type)
                        ),
                        span,
                    );
                }
            }
            UnaryOp::Not => {
                if not_equal(&expr_type, &Type::Bool) {
                    self.errors.add(
                        format!(
                            "Only booleans can be inverted. Cannot invert '{}'",
                            self.display(&expr_type)
                        ),
                        span,
                    );
                }
            }
        }
        expr_type
    }

    fn check_call(&mut self, (call, _): Spanned<&mut Call>) -> Type {
        let &FuncSignature {
            name: func_name,
            generics,
            params,
            return_type,
            num_locals: _,
        } = &self.func_signatures[call.func_id.get()];
        let args = &mut call.args;
        let mut generic_constraints = HashMap::new();
        debug_assert_eq!(
            args.len(),
            params.len(),
            "Argument count should have been checked in HIR"
        );
        for (arg, param) in std::iter::zip(args, params) {
            let ownership = match param.is_ref {
                true => ArgRef,
                false => Owned,
            };
            let arg_type = self.check_expr(arg, ownership);
            let (param_type, _) = &param.r#type;
            if does_not_conform_to(&arg_type, param_type) {
                self.errors.add(
                    format!(
                        "Expected a value of type '{}' but found a value of type '{}'",
                        self.display_with_generics(&param_type, generics),
                        self.display(&arg_type),
                    ),
                    arg.1,
                );
            } else if !generics.is_empty() {
                extract_generic_constraints(
                    &arg_type,
                    arg.1,
                    param_type,
                    param.name.1,
                    &mut generic_constraints,
                );
            }
        }
        let resolved = self.resolve_generic_constraints(
            generic_constraints,
            generics,
            func_name,
            "argument",
            "function",
        );
        substitute_generics(&return_type.0, &resolved)
    }

    fn check_list(&mut self, (list, span): Spanned<&mut List>) -> Type {
        if list.elements.is_empty() {
            self.errors.add(
                "An empty list must have an element type specified. Example: [<int>]",
                span,
            );
            return Type::UNKNOWN;
        }
        let first_element_type = self.check_expr(&mut list.elements[0], Owned);
        let first_element_span = list.elements[0].1;
        for element in &mut list.elements[1..] {
            let element_type = self.check_expr(element, Owned);
            if not_equal(&first_element_type, &element_type) {
                self.errors.add_with_context(
                    format!(
                        "All elements should have the same type (expected '{}'), but this one has type '{}'",
                        self.display(&first_element_type),
                        self.display(&element_type)
                    ),
                    element.1,
                    format!("While the first element has type '{}'", self.display(&first_element_type)),
                    first_element_span,
                );
            }
        }
        Type::List(Box::new(first_element_type))
    }

    fn check_map(&mut self, (map, span): Spanned<&mut Map>) -> Type {
        if map.pairs.is_empty() {
            self.errors.add(
                "An empty map must have a key and value type specified. Example: {<string, int>}",
                span,
            );
            return Type::Map {
                key: Box::new(Type::UNKNOWN),
                value: Box::new(Type::UNKNOWN),
            };
        }
        let first_key_type = self.check_expr(&mut map.pairs[0].key, Owned);
        let first_value_type = self.check_expr(&mut map.pairs[0].value, Owned);
        let first_key_span = map.pairs[0].key.1;
        let first_value_span = map.pairs[0].value.1;
        for Pair { key, value } in &mut map.pairs[1..] {
            macro_rules! check {
                ($first_type:expr, $first_span:expr, $var:ident, $str:literal) => {{
                    let r#type = self.check_expr($var, Owned);
                    if not_equal($first_type, &r#type) {
                        self.errors.add_with_context(
                            format!(
                                "All map {}s should have the same type, but this {} has type '{}'",
                                $str,
                                $str,
                                self.display(&r#type)
                            ),
                            $var.1,
                            format!(
                                "While the first {} has type '{}'",
                                $str,
                                self.display(&$first_type)
                            ),
                            $first_span,
                        );
                    }
                }};
            }
            check!(&first_key_type, first_key_span, key, "key");
            check!(&first_value_type, first_value_span, value, "value");
        }
        Type::Map {
            key: Box::new(first_key_type),
            value: Box::new(first_value_type),
        }
    }

    fn check_index(&mut self, (index, span): Spanned<&mut Index>) -> Type {
        let collection_type = self.check_expr(&mut index.collection, Owned);
        let index_type = self.check_expr(&mut index.index, Owned);
        match &index.collection.0 {
            // TODO: also detect this when index.expr is a variable instead
            Expr::EmptyList(_) => self.errors.add(
                format!("Getting an element from an empty list always fails"),
                span,
            ),
            Expr::EmptyMap(_) => self.errors.add(
                format!("Getting a value from an empty map always fails"),
                span,
            ),
            _ => {}
        }
        match collection_type {
            Type::List(ref element_type) => match index_type {
                Type::Int => element_type.deref().clone(),
                Type::Range => collection_type,
                index_type => {
                    if index_type.is_known() {
                        self.errors.add(
                            format!(
                                "Only 'int' and 'range' can be used to index into lists and strings, not '{}'",
                                self.display(&index_type)
                            ),
                            index.index.1,
                        );
                    }
                    Type::UNKNOWN
                }
            },
            Type::Map {
                key: key_type,
                value: value_type,
            } => {
                if not_equal(&index_type, &key_type) {
                    self.errors.add(
                        format!(
                            "The map's key type is '{}', but '{}' was used to access it",
                            self.display(&key_type),
                            self.display(&index_type)
                        ),
                        index.index.1,
                    );
                }
                *value_type
            }
            expr_type => {
                self.errors.add(
                    format!(
                        "Only 'string', 'list', and 'map' can be indexed, not '{}'",
                        self.display(&expr_type)
                    ),
                    index.collection.1,
                );
                Type::UNKNOWN
            }
        }
    }

    fn check_member(&mut self, (member, _): Spanned<&mut Member>) -> Type {
        let expr_type = self.check_expr(&mut member.expr, Owned);
        if !expr_type.is_known() {
            return Type::UNKNOWN;
        }
        let Type::Named { id, generics: _ } = expr_type else {
            self.errors.add(
                format!("Type '{}' does not have fields", self.display(&expr_type)),
                member.expr.1,
            );
            return Type::UNKNOWN;
        };
        member.type_id = id;
        if id == TypeId::UNKNOWN {
            return Type::UNKNOWN;
        }
        let type_def = &self.types[id.get()];
        match type_def
            .fields
            .iter()
            .position(|field| field.name.0 == member.member.0)
        {
            Some(field_index) => {
                member.field_index = field_index;
                type_def.fields[field_index].r#type.0.clone()
            }
            None => {
                self.errors.add(
                    format!(
                        "Type '{}' does not have a field named '{}'",
                        type_def.name.0, member.member.0
                    ),
                    member.member.1,
                );
                Type::UNKNOWN
            }
        }
    }

    fn check_type(&mut self, (r#type, span): &Spanned<Type>) {
        let Type::Named { id, generics } = r#type else {
            return;
        };
        let def = &self.types[id.get()];
        let def_generics_len = 0;
        // TODO: add generics to structs/enums

        if generics.len() != def_generics_len {
            self.errors.add(
                format!(
                    "The type '{}' has {} generics, but {} were provided",
                    def.name.0,
                    def_generics_len,
                    generics.len()
                ),
                *span,
            );
        }
    }

    fn check_builtin(&mut self, (builtin, span): Spanned<&mut Builtin>) -> Type {
        match builtin {
            Builtin::Print { args, newline: _ } => {
                // print(...) accepts any number of arguments of any type.
                for arg in args {
                    self.check_expr(arg, Owned);
                }
                Type::Nothing
            }
            Builtin::Len { collection } => {
                // len(list/map) accepts 1 argument that is either a list or map type.
                let collection_type = self.check_expr(collection, Owned);
                if !matches!(collection_type, Type::Map { .. } | Type::List(_)) {
                    self.errors.add(
                        format!(
                            "'len' takes a list or map as argument, not '{}'",
                            self.display(&collection_type)
                        ),
                        span,
                    );
                }
                Type::Int
            }
            Builtin::Contains { collection, key } => {
                // contains(list/map, value) accepts 2 arguments, where the first is either
                // a list or map type and the second is its element or key type.
                let collection_type = self.check_expr(collection, Owned);
                let key_type = self.check_expr(key, Owned);
                match collection_type {
                    Type::Map {
                        key: collection_key,
                        value: _,
                    } => {
                        if not_equal(&key_type, &collection_key) {
                            self.errors.add(
                                format!(
                                    "The second argument of 'contains' must be '{}', the key type of the map, not '{}'",
                                    self.display(&collection_key),
                                    self.display(&key_type),
                                ),
                                key.1,
                            );
                        }
                    }
                    Type::List(element) => {
                        if not_equal(&key_type, &element) {
                            self.errors.add(
                                format!(
                                    "The second argument of 'contains' must be '{}', the element type of the list, not '{}'",
                                    self.display(&element),
                                    self.display(&key_type),
                                ),
                                key.1,
                            );
                        }
                    }
                    _ => self.errors.add(
                        format!(
                            "The first argument of 'contains' must be a list or map, not '{}'",
                            self.display(&collection_type)
                        ),
                        collection.1,
                    ),
                }
                Type::Bool
            }
            Builtin::Push { list, value } => {
                // push(list, value) accepts 2 arguments, where the first
                // is a list type and the second is its element type.
                let list_type = self.check_expr(list, Owned);
                let value_type = self.check_expr(value, Owned);
                match list_type {
                    Type::List(element) => {
                        if not_equal(&value_type, &element) {
                            self.errors.add(
                                format!(
                                    "The second argument of 'push' must be '{}', the element type of the list, not '{}'",
                                    self.display(&element),
                                    self.display(&value_type),
                                ),
                                value.1,
                            );
                        }
                    }
                    _ => self.errors.add(
                        format!(
                            "The first argument of 'push' must be a list, not '{}'",
                            self.display(&list_type)
                        ),
                        list.1,
                    ),
                }
                Type::Nothing
            }
            Builtin::Insert { map, key, value } => {
                // push(list, value) accepts 2 arguments, where the first
                // is a list type and the second is its element type.
                let map_type = self.check_expr(map, Owned);
                let key_type = self.check_expr(key, Owned);
                let value_type = self.check_expr(value, Owned);
                match map_type {
                    Type::Map {
                        key: expected_key_type,
                        value: expected_value_type,
                    } => {
                        if not_equal(&key_type, &expected_key_type) {
                            self.errors.add(
                                format!(
                                    "The second argument of 'insert' must be '{}', the key type of the map, not '{}'",
                                    self.display(&expected_key_type),
                                    self.display(&key_type),
                                ),
                                key.1,
                            );
                        }
                        if not_equal(&value_type, &expected_value_type) {
                            self.errors.add(
                                format!(
                                    "The third argument of 'insert' must be '{}', the value type of the map, not '{}'",
                                    self.display(&expected_value_type),
                                    self.display(&value_type),
                                ),
                                value.1,
                            );
                        }
                    }
                    _ => self.errors.add(
                        format!(
                            "The first argument of 'insert' must be a map, not '{}'",
                            self.display(&map_type)
                        ),
                        map.1,
                    ),
                }
                Type::Nothing
            }
            Builtin::RemoveAt { list, index } => {
                // remove_at(list, index) accepts 2 arguments, where the first
                // is a list type and the second is Int.
                let list_type = self.check_expr(list, ArgRef);
                let index_type = self.check_expr(index, Owned);
                match list_type {
                    Type::List(element) => {
                        if not_equal(&index_type, &Type::Int) {
                            self.errors.add(
                                format!(
                                    "The second argument of 'remove_at' must be an 'Int' index, not '{}'",
                                    self.display(&index_type),
                                ),
                                index.1,
                            );
                        }
                        *element
                    }
                    _ => {
                        self.errors.add(
                            format!(
                                "The first argument of 'push' must be a list, not '{}'",
                                self.display(&list_type)
                            ),
                            list.1,
                        );
                        Type::UNKNOWN
                    }
                }
            }
            Builtin::ProjectDir => Type::string(),
            Builtin::Nothing => Type::Nothing,
            Builtin::ToChar(value) => {
                let value_type = self.check_expr(value, Owned);
                if not_equal(&value_type, &Type::Int) {
                    self.errors.add(
                        format!(
                            "Only 'int' can be converted to 'char', but found '{}'",
                            self.display(&value_type)
                        ),
                        value.1,
                    );
                }
                Type::Char
            }
            Builtin::ToInt(value) => {
                let value_type = self.check_expr(value, Owned);
                if not_equal(&value_type, &Type::Char) {
                    self.errors.add(
                        format!(
                            "Only 'char' can be converted to 'int', but found '{}'",
                            self.display(&value_type)
                        ),
                        value.1,
                    );
                }
                Type::Int
            }
            Builtin::CType(_) => Type::CType,
            Builtin::CStructType { fields } => {
                let fields_type = self.check_expr(fields, Owned);
                let expected_type = Type::List(Box::new(Type::CType));
                if not_equal(&fields_type, &expected_type) {
                    self.errors.add(
                        format!(
                            "Expected '{}', but found '{}'",
                            self.display(&expected_type),
                            self.display(&fields_type),
                        ),
                        fields.1,
                    )
                }
                Type::CType
            }
            Builtin::ToC { value, c_type } => {
                let value_type = self.check_expr(value, Owned);
                let expected_type = c_type.to_inne_type().unwrap();
                if not_equal(&value_type, &expected_type)
                    // Inne char -> uint32_t is also allowed
                    && (*c_type != CType::Uint32T || not_equal(&value_type, &Type::Char))
                {
                    self.errors.add(
                        format!(
                            "Expected type '{}', but found '{}'",
                            self.display(&expected_type),
                            self.display(&value_type)
                        ),
                        value.1,
                    );
                }
                Type::CValue
            }
            Builtin::FromC { value, c_type } => {
                let value_type = self.check_expr(value, Owned);
                if not_equal(&value_type, &Type::CValue) {
                    self.errors.add(
                        format!(
                            "Expected 'c_value', but found '{}'",
                            self.display(&value_type)
                        ),
                        value.1,
                    );
                }
                c_type.to_inne_type().unwrap()
            }
            Builtin::CGetField { value, field_index } => {
                let value_type = self.check_expr(value, Owned);
                let field_index_type = self.check_expr(field_index, Owned);
                if not_equal(&value_type, &Type::CValue) {
                    self.errors.add(
                        format!(
                            "Expected 'c_value', but found '{}'",
                            self.display(&value_type)
                        ),
                        value.1,
                    );
                }
                if not_equal(&field_index_type, &Type::Int) {
                    self.errors.add(
                        format!(
                            "The field index must be an 'int', but found '{}'",
                            self.display(&field_index_type)
                        ),
                        field_index.1,
                    );
                }
                Type::CValue
            }
            Builtin::DllOpen { path } => {
                let path_type = self.check_expr(path, Owned);
                if not_equal(&path_type, &Type::string()) {
                    self.errors.add(
                        format!(
                            "'dll_open' takes a string path, but found '{}'",
                            self.display(&path_type)
                        ),
                        path.1,
                    );
                }
                Type::Dll
            }
            Builtin::DllGetFunc {
                dll,
                name,
                arg_types,
                return_type,
            } => {
                let dll_type = self.check_expr(dll, Owned);
                let name_type = self.check_expr(name, Owned);
                let arg_types_type = self.check_expr(arg_types, Owned);
                let return_type_type = self.check_expr(return_type, Owned);
                if not_equal(&dll_type, &Type::Dll) {
                    self.errors.add(
                        format!(
                            "'dll_get_function' takes a 'dll' as first argument, but found '{}'",
                            self.display(&dll_type),
                        ),
                        dll.1,
                    );
                }
                if not_equal(&name_type, &Type::string()) {
                    self.errors.add(
                        format!(
                            "'dll_get_function' takes a 'string' function name as second argument, but found '{}'",
                            self.display(&name_type),
                        ),
                        name.1,
                    );
                }
                if not_equal(&arg_types_type, &Type::List(Box::new(Type::CType))) {
                    self.errors.add(
                        format!(
                            "'dll_get_function' takes a list of 'c_type's as third argument, but found '{}',",
                            self.display(&arg_types_type),
                        ),
                        arg_types.1,
                    );
                }
                if not_equal(&return_type_type, &Type::CType) {
                    self.errors.add(
                        format!(
                            "'dll_get_function' takes a 'c_type's as fourth argument, but found '{}',",
                            self.display(&return_type_type),
                        ),
                        return_type.1,
                    );
                }
                Type::DllFunc
            }
            Builtin::DllCall { dll_func, arg_list } => {
                let dll_func_type = self.check_expr(dll_func, Owned);
                let arg_list_type = self.check_expr(arg_list, Owned);
                if not_equal(&dll_func_type, &Type::DllFunc) {
                    self.errors.add(
                        format!(
                            "'dll_call' takes a 'dll_func' as first argument, but found '{}'",
                            self.display(&dll_func_type)
                        ),
                        dll_func.1,
                    );
                }
                if not_equal(&arg_list_type, &Type::List(Box::new(Type::CValue))) {
                    self.errors.add(
                        format!(
                            "'dll_call' takes a list of 'c_value's as second argument, but found '{}'",
                            self.display(&arg_list_type),
                        ),
                        arg_list.1,
                    );
                }
                Type::CValue
            }
        }
    }

    fn with_func_signature<T>(
        &mut self,
        func: &'hir FuncSignature<'hir>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        debug_assert!(self.current_func_signature.is_none());
        self.current_func_signature = Some(func);
        let value = self.with_generics(func.generics, f);
        self.current_func_signature = None;
        value
    }

    fn with_generics<T>(&mut self, generics: &'hir [Name], f: impl FnOnce(&mut Self) -> T) -> T {
        debug_assert!(self.current_generics.is_empty());
        self.current_generics = generics;
        let value = f(self);
        self.current_generics = &[];
        value
    }

    fn check_on_drop_func(
        &mut self,
        (func_id, span): Spanned<FuncId>,
        type_id: TypeId,
        name: Name,
        num_generics: usize,
    ) {
        let func = &self.func_signatures[func_id.get()];
        if func.params.len() != 1 {
            self.errors.add(
                format!(
                    "'on_drop' functions take one argument: a ref to the value being dropped, but found {}",
                    func.params.len(),
                ),
                span,
            );
            return;
        }
        let param = &func.params[0];
        let matches = param.is_ref && matches_named_type(&param.r#type.0, type_id, num_generics);
        if !matches {
            self.errors.add(
                format!(
                    "The 'on_drop' function must take 'ref {}{}'",
                    name.0,
                    DisplayUnknownGenerics { num_generics }
                ),
                span,
            );
        }
        if not_equal(&func.return_type.0, &Type::Nothing) {
            self.errors
                .add(format!("The 'on_drop' function must return nothing"), span);
        }
    }

    fn check_copy_func(
        &mut self,
        (func_id, span): Spanned<FuncId>,
        type_id: TypeId,
        name: Name,
        num_generics: usize,
    ) {
        let func = &self.func_signatures[func_id.get()];
        if func.params.len() != 1 {
            self.errors.add(
                format!(
                    "'copy_func' functions take one argument: a ref the value being copied, but found {}",
                    func.params.len(),
                ),
                span,
            );
            return;
        }
        let param = &func.params[0];
        let matches_param =
            param.is_ref && matches_named_type(&param.r#type.0, type_id, num_generics);
        if !matches_param {
            self.errors.add(
                format!(
                    "The 'copy_func' function must take 'ref {}{}'",
                    name.0,
                    DisplayUnknownGenerics { num_generics }
                ),
                span,
            )
        }
        let matches_return = matches_named_type(&func.return_type.0, type_id, num_generics);
        if !matches_return {
            self.errors.add(
                format!(
                    "The 'copy_func' function must return '{}{}'",
                    name.0,
                    DisplayUnknownGenerics { num_generics }
                ),
                span,
            )
        }
    }

    #[must_use]
    fn resolve_generic_constraints(
        &mut self,
        constraints: GenericConstraints,
        def_generics: &[Name],
        def_name: Name,
        item_text: &'static str,
        def_text: &'static str,
    ) -> Vec<Type> {
        let mut resolved = vec![Type::UnknownGeneric; def_generics.len()];
        for (generic_id, pairs) in constraints {
            let (first_type, first_span) = &pairs[0];
            if pairs.len() <= 1 {
                resolved[generic_id.get()] = pairs.into_iter().next().unwrap().0;
                continue;
            }
            let mut all_equal = true;
            for (r#type, span) in &pairs[1..] {
                if r#type == first_type {
                    continue;
                }
                all_equal = false;
                let generic = def_generics[generic_id.get()];
                if span == first_span {
                    self.errors.add_with_context(
                        format!(
                            "This {item_text} requires that generic '{}' of {def_text} '{}' is both '{}' and '{}'",
                            generic.0,
                            def_name.0,
                            self.display(&first_type),
                            self.display(&r#type),
                        ),
                        *span,
                        "Generic defined here",
                        generic.1,
                    );
                } else {
                    self.errors.add_with_contexts(
                        format!(
                            "This {item_text} requires that generic '{}' of {def_text} '{}' is '{}', but another requires that it is '{}'",
                            generic.0,
                            def_name.0,
                            self.display(&first_type),
                            self.display(&r#type),
                        ),
                        *first_span,
                        vec![
                            ("The other {item_text}".to_string(), *span),
                            ("Generic defined here".to_string(), generic.1)
                        ],
                    );
                }
                break;
            }
            if all_equal {
                resolved[generic_id.get()] = pairs.into_iter().next().unwrap().0;
            } else {
                resolved[generic_id.get()] = Type::UNKNOWN;
            }
        }
        resolved
    }

    fn display_with_generics<'a>(
        &'a self,
        r#type: &'a Type,
        generics: &'a [Name],
    ) -> Display<'a, &'a Type> {
        Display {
            types: &self.types,
            generic_names: generics,
            value: r#type,
        }
    }

    fn display<'a>(&'a self, r#type: &'a Type) -> Display<'a, &'a Type> {
        self.display_with_generics(r#type, self.current_generics)
    }
}

macro_rules! expand_not_equal {
    ($left:expr, $right:expr, $f:expr) => {
        match ($left, $right) {
            (Type::List(left), Type::List(right)) => $f(left, right),
            (
                Type::Map {
                    key: left_key,
                    value: left_value,
                },
                Type::Map {
                    key: right_key,
                    value: right_value,
                },
            ) => $f(left_key, right_key) || $f(left_value, right_value),
            (
                Type::Named {
                    id: left_id,
                    generics: left_generics,
                },
                Type::Named {
                    id: right_id,
                    generics: right_generics,
                },
            ) => {
                left_id != right_id
                    || left_generics.len() != right_generics.len()
                    || std::iter::zip(left_generics, right_generics)
                        .any(|(left, right)| $f(left, right))
            }
            (Type::Generic(left), Type::Generic(right)) => left != right,
            (Type::UnknownGeneric, _) => false,
            (_, Type::UnknownGeneric) => false,
            _ => std::mem::discriminant($left) != std::mem::discriminant($right),
        }
    };
}

/// Returns `true` if the types are definitively not equal.
/// References are ignored.
///
/// This function also returns `false` if either type is unknown.
fn not_equal(left: &Type, right: &Type) -> bool {
    left.is_known() && right.is_known() && expand_not_equal!(left, right, not_equal)
}

/// Returns `true` if `left` does not conform to `right`.
/// This means that the types are not equal *and* `right` is not a generic type.
///
/// This function also returns `false` if either type is unknown.
fn does_not_conform_to(left: &Type, right: &Type) -> bool {
    left.is_known()
        && right.is_known()
        && !matches!(right, Type::Generic(_))
        && expand_not_equal!(left, right, does_not_conform_to)
}

fn matches_named_type(r#type: &Type, expected_id: TypeId, expected_num_generics: usize) -> bool {
    match r#type {
        Type::Named { id, generics } => {
            *id == expected_id && generics.len() == expected_num_generics
        }
        _ => false,
    }
}

struct DisplayUnknownGenerics {
    num_generics: usize,
}

impl std::fmt::Display for DisplayUnknownGenerics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // "<?, ?>" for num_generics == 2
        if self.num_generics > 0 {
            f.write_str("<")?;
            for i in 0..self.num_generics {
                if i > 0 {
                    f.write_str(", ")?;
                }
                f.write_str("?")?;
            }
            f.write_str(">")?;
        }
        Ok(())
    }
}
