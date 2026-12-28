use std::collections::HashMap;

use crate::{
    Context, Error, Errors, START_FUNC_NAME, StringSegment, SymbolId, TypedHir, typed_hir as thir,
};

pub use crate::typed_hir::{CType, FuncId, GlobalId, Type, TypeDef, TypeId};

mod display;

// TODO: reachability analysis
//       - check that non-void functions always return
//       - warn for unused code
//       - check for tautological conditions

// TODO: operator string(x) for value->string
// TODO: format strings
// TODO: print(...) without trailing newline

// TODO: optimization where Copy is skipped when a value is not otherwise used

pub struct Mir {
    pub types: Vec<TypeInfo>,
    /// The last function is the %start function, so the entrypoint of the program.
    pub funcs: Vec<Func>,
    pub num_globals: usize,
}

pub struct TypeInfo {
    pub name: String,
    pub field_names: Vec<String>,
    pub variant_names: Vec<String>,
}

// Requires an active context.
impl From<&thir::TypeDef> for TypeInfo {
    fn from(type_def: &thir::TypeDef) -> Self {
        TypeInfo {
            name: type_def.name.0.to_string(),
            field_names: type_def
                .fields
                .iter()
                .map(|field| field.name.0.to_string())
                .collect(),
            variant_names: type_def
                .variants
                .iter()
                .map(|variant| variant.name.0.to_string())
                .collect(),
        }
    }
}

utils::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub BlockId with Display
}
utils::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub LocalId with Display
}

impl BlockId {
    pub const FINISHED: Self = Self(usize::MAX);
    pub const DEFAULT: Self = Self(usize::MAX - 1);
}

impl LocalId {
    pub const RETURN_VALUE: Self = Self(0);
}

enum Target {
    New,
    To(thir::VarId),
}

use Target::*;

#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    /// Stack space (in number of values) used by this function.    
    pub stack_space: usize,
    /// The basic blocks of the function.
    /// This is always at least 1 because the function has a return block.
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone)]
pub struct Global {
    pub name: String,
    /// Stack space (in number of values) used by this global for its computation.
    pub stack_space: usize,
    pub stmts: Vec<Stmt>,
}

/// A basic block.
#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub branch: Branch,
}

#[derive(Debug, Clone)]
pub enum Branch {
    Jump(BlockId),
    Cond {
        cond: LocalId,
        true_target: BlockId,
        false_target: BlockId,
    },
    Return,
}

#[derive(Debug, Clone)]
pub enum Op {
    Assign {
        /// Must be a pointer.
        target: LocalId,
        value: LocalId,
    },
    /// May only be used in the %init function, exactly once for each global.
    AssignToGlobal {
        target: GlobalId,
        value: LocalId,
    },
    PointToLocal(LocalId),
    PointToIndex {
        collection: LocalId,
        index: LocalId,
    },
    // TODO: merge with PointToIndex
    PointToField {
        r#struct: LocalId,
        field_index: usize,
    },
    Global(GlobalId),
    Deref(LocalId),
    /// Takes a pointer and makes a deep copy of the underlying object.
    Copy(LocalId),
    Add(Binary),
    Sub(Binary),
    Mul(Binary),
    Div(Binary),
    Mod(Binary),
    Eq(Binary),
    Neq(Binary),
    Lt(Binary),
    Leq(Binary),
    Gt(Binary),
    Geq(Binary),
    And(Binary),
    Or(Binary),
    Neg(LocalId),
    Not(LocalId),
    Constant(Constant),
    CStructType {
        fields: LocalId,
    },
    Call {
        func_id: FuncId,
        args: Vec<LocalId>,
    },
    List(Vec<LocalId>),
    Map(Vec<Pair>),
    Index {
        expr: LocalId,
        index: LocalId,
    },
    /// Combined enum+struct type.
    EnumStruct {
        type_id: TypeId,
        variant: Option<Variant>,
        fields: Vec<LocalId>,
    },
    Member {
        expr: LocalId,
        field_index: usize,
    },
    IsVariant {
        expr: LocalId,
        variant_index: usize,
    },
    GetPayload(LocalId),
    Print {
        args: Vec<LocalId>,
    },
    Len(LocalId),
    Contains {
        collection: LocalId,
        key: LocalId,
    },
    Push {
        list: LocalId,
        value: LocalId,
    },
    RemoveAt {
        list: LocalId,
        index: LocalId,
    },
    Format {
        args: Vec<LocalId>,
    },
    Range {
        start: LocalId,
        end: LocalId,
    },
    IntoIter(LocalId),
    Next {
        target: LocalId,
        iter: LocalId,
    },
    ProjectDir {
        path: String,
    },
    Nothing,
    ToChar(LocalId),
    ToInt(LocalId),
    ToC {
        value: LocalId,
        c_type: CType,
    },
    FromC {
        value: LocalId,
        c_type: CType,
    },
    CGetField {
        value: LocalId,
        field_index: LocalId,
    },
    CGetPtr {
        value: LocalId,
    },
    DllOpen {
        path: LocalId,
    },
    DllGetFunc {
        dll: LocalId,
        name: LocalId,
        arg_types: LocalId,
        return_type: LocalId,
    },
    DllCall {
        dll_func: LocalId,
        arg_list: LocalId,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Binary {
    pub left: LocalId,
    pub right: LocalId,
}

#[derive(Debug, Clone, Copy)]
pub struct Pair {
    pub key: LocalId,
    pub value: LocalId,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub local_id: LocalId,
    pub op: Op,
}

#[derive(Debug, Clone, Copy)]
pub struct Variant {
    pub index: usize,
    pub payload: Option<LocalId>,
}

pub type Int = i64;

// Separated from interpreter::Value, because Value is not Send+Sync.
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
    Type {
        type_id: TypeId,
        variant: Option<ConstantVariant>,
        fields: Vec<Self>,
    },
    CType(CType),
}

#[derive(Debug, Clone)]
pub struct ConstantVariant {
    pub index: usize,
    pub payload: Option<Box<Constant>>,
}

pub fn construct_mir<'ir>(
    ctx: &mut Context,
    typed_hir: &'ir TypedHir,
    project_dir: impl ToString,
) -> (Option<Mir>, Vec<Error>) {
    let start_func_symbol_id = ctx.symbols.get_or_add(START_FUNC_NAME);
    ctx.with(|| Constructor::map_typed_hir(typed_hir, project_dir, start_func_symbol_id))
}

struct Constructor {
    errors: Errors,
    /// Path to the project directory.
    /// Must be a UTF-8 string as it can otherwise not be converted to a Inne string.
    project_dir: String,
}

impl Constructor {
    pub fn map_typed_hir(
        typed_hir: &TypedHir,
        project_dir: impl ToString,
        start_func_symbol_id: SymbolId,
    ) -> (Option<Mir>, Vec<Error>) {
        let mut _self = Self {
            errors: Errors::new(),
            project_dir: project_dir.to_string(),
        };
        let mut funcs = typed_hir
            .funcs
            .iter()
            .map(|func| _self.map_func(func))
            .collect::<Vec<_>>();
        let start_func = _self.create_start_func(
            &mut funcs,
            &typed_hir.globals,
            &typed_hir.dependency_start_funcs,
            typed_hir.main_func_id,
            start_func_symbol_id,
        );
        funcs.push(start_func);
        let errors = _self.errors.into_inner();
        if !errors.is_empty() {
            return (None, errors);
        }
        let types = typed_hir.types.iter().map(TypeInfo::from).collect();
        (
            Some(Mir {
                types,
                funcs,
                num_globals: typed_hir.globals.len(),
            }),
            errors,
        )
    }

    fn create_start_func(
        &mut self,
        funcs: &mut Vec<Func>,
        globals: &[thir::Global],
        dependency_start_funcs: &[Func],
        main_func_id: FuncId,
        start_func_symbol_id: SymbolId,
    ) -> Func {
        let mut builder = FuncBuilder::new(start_func_symbol_id, 0);
        for func in dependency_start_funcs {
            let func_id = FuncId(funcs.len());
            funcs.push(func.clone());
            let call_dependency_start = Op::Call {
                func_id,
                args: Vec::new(),
            };
            let _ = builder.push_op(call_dependency_start, New);
        }
        for global in globals {
            self.map_global(global, &mut builder);
        }
        let call_main = Op::Call {
            func_id: main_func_id,
            args: Vec::new(),
        };
        let _ = builder.push_op(call_main, New);
        builder.finish_block(Branch::Return);
        builder.build()
    }

    fn map_func<'thir>(&mut self, func: &'thir thir::Func) -> Func {
        let stmts = match &func.body {
            thir::FuncBody::Normal(stmts) => stmts,
            thir::FuncBody::Compiled(func) => return func.clone(),
        };
        let mut builder = FuncBuilder::new(func.name.0, func.num_locals);
        self.map_scope(stmts, None, &mut builder);
        builder.finish_block(Branch::Return);
        builder.build()
    }

    fn map_global(&mut self, global: &thir::Global, builder: &mut FuncBuilder) {
        match &global.value {
            thir::GlobalValue::Normal(value) => {
                let value_id = self.map_expr(&value.0, New, builder);
                let _ = builder.push_op(
                    Op::AssignToGlobal {
                        target: global.id,
                        value: value_id,
                    },
                    New,
                );
            }
            thir::GlobalValue::Compiled => {}
        }
    }

    /// `loop_block_ids` are the block IDs for statements to jump to on `(continue, break)`.
    fn map_scope<'thir>(
        &mut self,
        stmts: &'thir [thir::Stmt],
        loop_block_ids: Option<(BlockId, BlockId)>,
        builder: &mut FuncBuilder,
    ) {
        for stmt in stmts {
            match stmt {
                thir::Stmt::VarDef(thir::VarDef { id, name: _, value }) => {
                    self.map_expr(&value.0, To(*id), builder);
                }
                thir::Stmt::Expr(expr) => {
                    self.map_expr(&expr.0, New, builder);
                }
                thir::Stmt::Assign(thir::Assign { op, target, value }) => {
                    let target_id = self.map_expr(&target.0, New, builder);
                    let mut value_id = self.map_expr(&value.0, New, builder);

                    use thir::AssignOp::*;
                    if op.0 != Assign {
                        // Rewrite statements such as `x += 1` to `x = x + 1`
                        let args = Binary {
                            left: builder.push_op(Op::Copy(target_id), New),
                            right: value_id,
                        };
                        let op = match op.0 {
                            Add => Op::Add,
                            Sub => Op::Sub,
                            Mul => Op::Mul,
                            Div => Op::Div,
                            Mod => Op::Mod,
                            Assign => unreachable!(),
                        }(args);
                        value_id = builder.push_op(op, New);
                    }
                    let _ = builder.push_op(
                        Op::Assign {
                            target: target_id,
                            value: value_id,
                        },
                        New,
                    );
                }
                thir::Stmt::If(thir::If { choices, r#else }) => {
                    let end_block_id = builder.create_block();
                    for (i, thir::Choice { cond, then }) in choices.iter().enumerate() {
                        let cond_id = self.map_expr(&cond.0, New, builder);
                        let next_block_id = if i + 1 == choices.len() && r#else.is_none() {
                            end_block_id
                        } else {
                            builder.create_block()
                        };
                        // If the condition is false, skip its 'then' block.
                        let body_block_id = builder.create_block();
                        builder.cond_jump_to(cond_id, body_block_id, next_block_id);
                        self.map_scope(then, loop_block_ids, builder);
                        builder.push_jump(end_block_id, next_block_id);
                    }
                    if let Some(r#else) = r#else {
                        self.map_scope(r#else, loop_block_ids, builder);
                        builder.jump_to(end_block_id);
                    }
                }
                thir::Stmt::Match(thir::Match { expr, arms }) => {
                    let expr_id = self.map_expr(&expr.0, New, builder);
                    let end_block_id = if arms.is_empty() {
                        // There is no branch if there are no match arms,
                        // so there is no 'end' block either.
                        BlockId::DEFAULT
                    } else {
                        builder.create_block()
                    };
                    for (i, thir::MatchArm { pattern, body }) in arms.iter().enumerate() {
                        match pattern {
                            thir::Pattern::Variant {
                                variant_index,
                                name: _,
                                payload,
                            } => {
                                debug_assert_ne!(*variant_index, usize::MAX);
                                let next_block_id = if i + 1 == arms.len() {
                                    end_block_id
                                } else {
                                    builder.create_block()
                                };
                                let cond_id = builder.push_op(
                                    Op::IsVariant {
                                        expr: expr_id,
                                        variant_index: *variant_index,
                                    },
                                    New,
                                );
                                // Since matches are always complete, the last arm's condition
                                // is always true, so we skip the check.
                                if i + 1 < arms.len() {
                                    // If the condition is false, skip its 'body' block.
                                    let body_block_id = builder.create_block();
                                    builder.cond_jump_to(cond_id, body_block_id, next_block_id);
                                }
                                if let Some((var_id, _)) = payload {
                                    let _ = builder.push_op(Op::GetPayload(expr_id), To(*var_id));
                                }
                                self.map_scope(body, loop_block_ids, builder);
                                builder.push_jump(end_block_id, next_block_id);
                            }
                        }
                    }
                }
                // TODO: warn about modifying a collection that is being iterated over
                thir::Stmt::For(thir::For {
                    iter,
                    body,
                    var_id,
                    var: _,
                }) => {
                    // blocks:
                    // - init -> next
                    // - next -> body/end
                    // - body -> next
                    let end_block_id = builder.create_block();
                    // Init block
                    let into_iter_id = self.map_expr(&iter.0, New, builder);
                    let iter_id = builder.push_op(Op::IntoIter(into_iter_id), New);
                    let next_block_id = builder.create_block();
                    builder.jump_to(next_block_id);
                    // Next block
                    let var_id = builder.push_constant(Constant::Nothing, To(*var_id));
                    let cond_id = builder.push_op(
                        Op::Next {
                            target: var_id,
                            iter: iter_id,
                        },
                        New,
                    );
                    let body_block_id = builder.create_block();
                    builder.cond_jump_to(cond_id, body_block_id, end_block_id);
                    // Body block
                    self.map_scope(body, Some((next_block_id, end_block_id)), builder);
                    builder.push_jump(next_block_id, end_block_id);
                }
                thir::Stmt::While(thir::While { cond, body }) => {
                    // blocks:
                    // - cond -> body/end
                    // - body -> cond
                    let end_block_id = builder.create_block();
                    let cond_block_id = builder.create_block();
                    builder.jump_to(cond_block_id);
                    // Cond block
                    let cond_id = self.map_expr(&cond.0, New, builder);
                    let body_block_id = builder.create_block();
                    builder.cond_jump_to(cond_id, body_block_id, end_block_id);
                    // Body block
                    self.map_scope(body, Some((cond_block_id, end_block_id)), builder);
                    builder.push_jump(cond_block_id, end_block_id);
                }
                thir::Stmt::Loop(thir::Loop { body }) => {
                    // blocks:
                    // - body -> body/end
                    let end_block_id = builder.create_block();
                    let body_block_id = builder.create_block();
                    builder.jump_to(body_block_id);
                    // Body block
                    self.map_scope(body, Some((body_block_id, end_block_id)), builder);
                    builder.push_jump(body_block_id, end_block_id);
                }
                thir::Stmt::Break(span) => match loop_block_ids {
                    Some((_, break_block_id)) => {
                        builder.finish_block(Branch::Jump(break_block_id));
                        // TODO: warn for unreachable code if there are stmts after this 'break'
                        break;
                    }
                    None => {
                        self.errors
                            .add("'break' may only be used inside of a loop.", *span);
                    }
                },
                thir::Stmt::Continue(span) => match loop_block_ids {
                    Some((continue_block_id, _)) => {
                        builder.finish_block(Branch::Jump(continue_block_id));
                        // TODO: warn for unreachable code if there are stmts after this 'continue'
                        break;
                    }
                    None => {
                        self.errors
                            .add("'continue' may only be used inside of a loop.", *span);
                    }
                },
                thir::Stmt::Return((value, _)) => {
                    if let Some(value) = value {
                        // TODO: get rid of Assign here and just set the expr Target to LocalId::RETURN_VALUE
                        let target_id =
                            builder.push_op(Op::PointToLocal(LocalId::RETURN_VALUE), New);
                        let value_id = self.map_expr(&value.0, New, builder);
                        let _ = builder.push_op(
                            Op::Assign {
                                target: target_id,
                                value: value_id,
                            },
                            New,
                        );
                    }
                    builder.finish_block(Branch::Return);
                    // TODO: warn for unreachable code if there are stmts after this 'return'
                    break;
                }
            }
        }
        // TODO: drop declared variables that hold pointers
    }

    fn map_expr<'thir>(
        &mut self,
        expr: &'thir thir::Expr,
        target: Target,
        builder: &mut FuncBuilder,
    ) -> LocalId {
        match expr {
            thir::Expr::Binary(thir::Binary { op, left, right }) => {
                let left_id = self.map_expr(&left.0, New, builder);
                let right_id = self.map_expr(&right.0, New, builder);
                use thir::BinaryOp::*;
                let args = Binary {
                    left: left_id,
                    right: right_id,
                };
                let op = match op.0 {
                    Add => Op::Add,
                    Sub => Op::Sub,
                    Mul => Op::Mul,
                    Div => Op::Div,
                    Mod => Op::Mod,
                    Eq => Op::Eq,
                    NotEq => Op::Neq,
                    Lt => Op::Lt,
                    Leq => Op::Leq,
                    Gt => Op::Gt,
                    Geq => Op::Geq,
                    And => Op::And,
                    Or => Op::Or,
                }(args);
                builder.push_op(op, target)
            }
            thir::Expr::Unary(thir::Unary { op, expr }) => {
                let expr_id = self.map_expr(&expr.0, New, builder);
                use thir::UnaryOp::*;
                let op = match op.0 {
                    Neg => Op::Neg,
                    Not => Op::Not,
                }(expr_id);
                builder.push_op(op, target)
            }
            thir::Expr::Call(thir::Call {
                name: _,
                func_id,
                args,
            }) => {
                let arg_ids = args
                    .iter()
                    .map(|arg| self.map_expr(&arg.0, New, builder))
                    .collect();
                builder.push_op(
                    Op::Call {
                        func_id: *func_id,
                        args: arg_ids,
                    },
                    target,
                )
            }
            thir::Expr::Var(id) => var_to_local(*id),
            thir::Expr::VarRef(id) => builder.push_op(Op::PointToLocal(var_to_local(*id)), target),
            thir::Expr::Int(int) => builder.push_constant(Constant::Int(*int), target),
            thir::Expr::Bool(bool) => builder.push_constant(Constant::Bool(*bool), target),
            thir::Expr::String(string) => builder.push_string(*string, target),
            thir::Expr::Char(char) => builder.push_constant(Constant::Char(*char), target),
            thir::Expr::Range(thir::Range { start, end }) => {
                let start = self.map_expr(&start.0, New, builder);
                let end = self.map_expr(&end.0, New, builder);
                builder.push_op(Op::Range { start, end }, target)
            }
            thir::Expr::EmptyList(_) => builder.push_op(Op::List(Vec::new()), target),
            thir::Expr::List(thir::List { elements }) => {
                let elements = elements
                    .iter()
                    .map(|elem| self.map_expr(&elem.0, New, builder))
                    .collect();
                builder.push_op(Op::List(elements), target)
            }
            thir::Expr::EmptyMap(_) => builder.push_op(Op::Map(Vec::new()), target),
            thir::Expr::Map(thir::Map { pairs }) => {
                let pairs = pairs
                    .iter()
                    .map(|pair| Pair {
                        key: self.map_expr(&pair.key.0, New, builder),
                        value: self.map_expr(&pair.value.0, New, builder),
                    })
                    .collect();
                builder.push_op(Op::Map(pairs), target)
            }
            thir::Expr::Index(thir::Index { expr, index }) => {
                let expr = self.map_expr(&expr.0, New, builder);
                let index = self.map_expr(&index.0, New, builder);
                builder.push_op(Op::Index { expr, index }, target)
            }
            thir::Expr::EnumStructLiteral(thir::EnumStructLiteral {
                type_id,
                name: _,
                variant,
                fields,
            }) => {
                let variant = variant.as_ref().map(
                    |thir::VariantLiteral {
                         index,
                         name: _,
                         payload,
                     }| Variant {
                        index: *index,
                        payload: payload
                            .as_ref()
                            .map(|payload| self.map_expr(&payload.0, New, builder)),
                    },
                );
                let fields = fields
                    .iter()
                    .map(|field| self.map_expr(&field.value.0, New, builder))
                    .collect();
                builder.push_op(
                    Op::EnumStruct {
                        type_id: *type_id,
                        variant,
                        fields,
                    },
                    target,
                )
            }
            thir::Expr::Member(thir::Member {
                type_id: _,
                field_index,
                expr,
                member: _,
            }) => {
                debug_assert_ne!(*field_index, usize::MAX, "Unset field_index reached MIR");
                let expr_id = self.map_expr(&expr.0, New, builder);
                builder.push_op(
                    Op::Member {
                        expr: expr_id,
                        field_index: *field_index,
                    },
                    target,
                )
            }
            thir::Expr::FormatString(thir::FormatString { segments, end_text }) => {
                let mut args = Vec::with_capacity(2 * segments.len() + 1);
                for (text, expr) in segments {
                    args.push(builder.push_string(text.0, New));
                    args.push(self.map_expr(&expr.0, New, builder));
                }
                if !end_text.0.is_empty() {
                    args.push(builder.push_string(end_text.0, New));
                }
                builder.push_op(Op::Format { args }, target)
            }
            thir::Expr::Deref(expr) => {
                let expr_id = self.map_expr(expr, New, builder);
                builder.push_op(Op::Deref(expr_id), target)
            }
            thir::Expr::Copy(expr) => {
                let expr_id = self.map_expr(expr, New, builder);
                builder.push_op(Op::Copy(expr_id), target)
            }
            thir::Expr::Global(id) => builder.push_op(Op::Global(*id), target),
            thir::Expr::Builtin(builtin) => {
                let mut map = |arg: &thir::SpannedExpr| self.map_expr(&arg.0, New, builder);
                let op = match builtin {
                    thir::Builtin::Print { args } => Op::Print {
                        args: args.iter().map(map).collect(),
                    },
                    thir::Builtin::Len { collection } => Op::Len(map(collection)),
                    thir::Builtin::Contains { collection, key } => Op::Contains {
                        collection: map(collection),
                        key: map(key),
                    },
                    thir::Builtin::Push { list, value } => Op::Push {
                        list: map(list),
                        value: map(value),
                    },
                    thir::Builtin::RemoveAt { list, index } => Op::RemoveAt {
                        list: map(list),
                        index: map(index),
                    },
                    thir::Builtin::ProjectDir => Op::ProjectDir {
                        path: self.project_dir.clone(),
                    },
                    thir::Builtin::Nothing => Op::Nothing,
                    thir::Builtin::ToChar(value) => Op::ToChar(map(value)),
                    thir::Builtin::ToInt(value) => Op::ToInt(map(value)),
                    thir::Builtin::CType(c_type) => Op::Constant(Constant::CType(c_type.clone())),
                    thir::Builtin::CStructType { fields } => Op::CStructType {
                        fields: map(fields),
                    },
                    thir::Builtin::ToC { value, c_type } => Op::ToC {
                        value: map(value),
                        c_type: c_type.clone(),
                    },
                    thir::Builtin::FromC { value, c_type } => Op::FromC {
                        value: map(value),
                        c_type: c_type.clone(),
                    },
                    thir::Builtin::CGetField { value, field_index } => Op::CGetField {
                        value: map(value),
                        field_index: map(field_index),
                    },
                    thir::Builtin::CGetPtr { value } => Op::CGetPtr { value: map(value) },
                    thir::Builtin::DllOpen { path } => Op::DllOpen { path: map(path) },
                    thir::Builtin::DllGetFunc {
                        dll,
                        name,
                        arg_types,
                        return_type,
                    } => Op::DllGetFunc {
                        dll: map(dll),
                        name: map(name),
                        arg_types: map(arg_types),
                        return_type: map(return_type),
                    },
                    thir::Builtin::DllCall { dll_func, arg_list } => Op::DllCall {
                        dll_func: map(dll_func),
                        arg_list: map(arg_list),
                    },
                };
                builder.push_op(op, target)
            }
            thir::Expr::Unknown => {
                unreachable!("Found typed_hir::Expr::Unknown while trying to construct MIR")
            }
        }
    }
}

// TODO: merge with Constructor
struct FuncBuilder {
    /// Function name.
    name: String,
    /// Counter for the number of locals in this function.
    num_locals: usize,
    /// Total number of blocks, including partial ones.
    num_blocks: usize,
    current_block: (BlockId, Vec<Stmt>),
    queued_blocks: HashMap<BlockId, Vec<Stmt>>,
    finished_blocks: Vec<(BlockId, Block)>,
}

impl FuncBuilder {
    pub fn new(name: SymbolId, num_declared_locals: usize) -> Self {
        Self {
            name: name.to_string(),
            num_locals: 1 + num_declared_locals, // The return value and VarDecl locals exists at the start.
            num_blocks: 1,                       // Only the current block exists at the start.
            current_block: (BlockId(0), Vec::new()),
            queued_blocks: HashMap::new(),
            finished_blocks: Vec::new(),
        }
    }

    /// Creates a local for a statement without requiring a body.
    pub fn create_local(&mut self) -> LocalId {
        let id = LocalId(self.num_locals);
        self.num_locals += 1;
        id
    }

    #[must_use]
    pub fn push_op(&mut self, op: Op, target: Target) -> LocalId {
        debug_assert_ne!(self.current_block.0, BlockId::FINISHED);
        let local_id = match target {
            New => self.create_local(),
            To(var_id) => var_to_local(var_id),
        };
        self.current_block.1.push(Stmt { local_id, op });
        local_id
    }

    #[must_use]
    pub fn push_constant(&mut self, value: Constant, target: Target) -> LocalId {
        self.push_op(Op::Constant(value), target)
    }

    #[must_use]
    pub fn push_string(&mut self, text: StringSegment, target: Target) -> LocalId {
        self.push_op(
            Op::Constant(text.with_chars(|chars| Constant::List {
                elements: chars.map(Constant::Char).collect(),
                is_string: true,
            })),
            target,
        )
    }

    /// Creates a new block and returns its ID, but does not enter it.
    pub fn create_block(&mut self) -> BlockId {
        let id = BlockId(self.num_blocks);
        debug_assert!(id != BlockId::FINISHED);
        self.num_blocks += 1;
        self.queued_blocks.insert(id, Vec::new());
        id
    }

    /// Pushes an unconditional jump to `block_id` and also moves to it.
    pub fn jump_to(&mut self, block_id: BlockId) {
        debug_assert_ne!(self.current_block.0, block_id);
        self.push_jump(block_id, block_id);
    }

    /// Moves the cursor to `move_to_block_id` after pushing a jump to `target_block_id`.
    /// Does not push the jump (but still moves the cursor) if the current block is finished.
    pub fn push_jump(&mut self, target_block_id: BlockId, move_to_block_id: BlockId) {
        debug_assert_ne!(self.current_block.0, move_to_block_id);
        let (id, stmts) = std::mem::replace(
            &mut self.current_block,
            self.queued_blocks.remove_entry(&move_to_block_id).unwrap(),
        );
        if id != BlockId::FINISHED {
            let block = Block {
                stmts,
                branch: Branch::Jump(target_block_id),
            };
            self.finished_blocks.push((id, block));
        }
    }

    /// Moves the cursor to `true_id` after pushing a conditional jump to either `true_id` or `false_id`.
    /// Does not push the jump (but still moves the cursor) if the current block is finished.
    pub fn cond_jump_to(&mut self, cond: LocalId, true_id: BlockId, false_id: BlockId) {
        // Negates the condition because that tends to keep the MIR stmt ordering the same as in HIR.
        // NOTE: The Not needs to be pushed before replacing the current block.
        let not_cond = if self.current_block.0 != BlockId::FINISHED {
            self.push_op(Op::Not(cond), New)
        } else {
            LocalId(usize::MAX) // Not actually used, but satisfies the compiler.
        };
        let (id, stmts) = std::mem::replace(
            &mut self.current_block,
            self.queued_blocks.remove_entry(&true_id).unwrap(),
        );
        if id != BlockId::FINISHED {
            let block = Block {
                stmts,
                branch: Branch::Cond {
                    cond: not_cond,
                    true_target: false_id, // false_id because the condition is negated
                    false_target: true_id,
                },
            };
            self.finished_blocks.push((id, block));
        }
    }

    /// Finishes the current block and then moves the builder into the FINISHED state.
    /// This means that further writes should not be performed without moving
    /// the cursor to a different block first.
    /// If there current block is already finished, then this does nothing.
    pub fn finish_block(&mut self, branch: Branch) {
        if self.current_block.0 != BlockId::FINISHED {
            let (id, stmts) =
                std::mem::replace(&mut self.current_block, (BlockId::FINISHED, Vec::new()));
            let block = Block { stmts, branch };
            self.finished_blocks.push((id, block));
        }
    }

    pub fn build(mut self) -> Func {
        debug_assert!(self.current_block.1.is_empty());
        debug_assert!(!self.queued_blocks.contains_key(&BlockId::FINISHED));
        debug_assert!(self.queued_blocks.is_empty());

        // Replace placeholder block IDs with new ones now that their final positions are known.
        {
            let mut id_map = Vec::from_iter(std::iter::repeat_n(
                BlockId(usize::MAX),
                self.finished_blocks.len(),
            ));
            for (new_id, (old_id, _)) in self.finished_blocks.iter().enumerate() {
                debug_assert_ne!(*old_id, BlockId::FINISHED);
                id_map[old_id.get()] = BlockId(new_id);
            }
            for (_, block) in &mut self.finished_blocks {
                match &mut block.branch {
                    Branch::Jump(target) => *target = id_map[target.get()],
                    Branch::Cond {
                        cond: _,
                        true_target,
                        false_target,
                    } => {
                        *true_target = id_map[true_target.get()];
                        *false_target = id_map[false_target.get()];
                    }
                    Branch::Return => {}
                }
            }
        }
        Func {
            name: self.name,
            stack_space: self.num_locals,
            blocks: self
                .finished_blocks
                .into_iter()
                .map(|(_, block)| block)
                .collect(),
        }
    }
}

fn var_to_local(var_id: thir::VarId) -> LocalId {
    // The first LocalId is always the return value, followed by variable declarations.
    LocalId(1 + var_id.get())
}
