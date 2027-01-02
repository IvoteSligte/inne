use std::collections::HashMap;

use crate::{
    Context, Error, Errors, START_FUNC_NAME, StringSegment, SymbolId, TypedHir, typed_hir as thir,
};

pub use crate::typed_hir::{CType, EnumStruct, FuncId, GlobalId, Type, TypeId};

mod builder;
mod display;

use builder::{FuncBuilder, Scope};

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
    pub on_drop: Option<FuncId>,
    pub copy_func: Option<FuncId>,
}

// Requires an active context.
impl From<&thir::EnumStruct> for TypeInfo {
    fn from(type_def: &thir::EnumStruct) -> Self {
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
            on_drop: type_def.on_drop.map(|(func_id, _)| func_id),
            copy_func: type_def.copy_func.map(|(func_id, _)| func_id),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    New,
    To(thir::VarId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ownership {
    Ref,
    Owned,
    DontCare,
}

use Ownership::*;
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

#[derive(Debug, Clone)]
pub struct Stmt {
    pub local_id: LocalId,
    pub op: Op,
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
    PointToField {
        expr: LocalId,
        field_index: usize,
    },
    Global(GlobalId),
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
    /// Combined enum+struct type.
    EnumStruct {
        type_id: TypeId,
        variant: Option<Variant>,
        fields: Vec<LocalId>,
    },
    IsVariant {
        expr: LocalId,
        variant_index: usize,
    },
    GetPayload(LocalId),
    Print {
        args: Vec<LocalId>,
        newline: bool,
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
    Insert {
        map: LocalId,
        key: LocalId,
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
    /// Drops a value stored on the stack.
    Drop(LocalId),
    /// Drops a value through a pointer stored on the stack.
    DropInPlace(LocalId),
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
        // TODO: drop globals (including those of dependencies)
        builder.finish_block(Branch::Return);
        builder.build()
    }

    fn map_func<'thir>(&mut self, func: &'thir thir::Func) -> Func {
        let stmts = match &func.body {
            thir::FuncBody::Normal(stmts) => stmts,
            thir::FuncBody::Compiled(func) => return func.clone(),
        };
        let mut builder = FuncBuilder::new(func.name.0, func.num_locals);
        let scope = Scope {
            parent: None,
            drop_locals: func
                .params
                .iter()
                .map(|param| var_to_local(param.var_id))
                .collect(),
        };
        self.map_scope(stmts, None, scope, &mut builder);
        builder.finish_block(Branch::Return);
        builder.build()
    }

    fn map_global(&mut self, global: &thir::Global, builder: &mut FuncBuilder) {
        match &global.value {
            thir::GlobalValue::Normal(value) => {
                let value_id = self.map_expr(&value.0, New, Owned, builder);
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
        mut scope: Scope<'_>,
        builder: &mut FuncBuilder,
    ) {
        macro_rules! map_expr {
            ($expr:expr, $target:expr, $ownership:expr) => {
                self.map_expr(&$expr.0, $target, $ownership, builder)
            };
        }
        for stmt in stmts {
            match stmt {
                thir::Stmt::VarDef(thir::VarDef { id, name: _, value }) => {
                    // TODO: Make the IDs sorted, since the pointer currently points
                    // to a local ID after its own, which is a bit confusing.
                    let local_id = map_expr!(value, To(*id), Owned);
                    scope.drop_locals.push(local_id); // Drop at end of scope.
                }
                thir::Stmt::Expr(expr) => {
                    let local_id = map_expr!(expr, New, DontCare);
                    builder.push_drop(local_id); // Drop immediately.
                }
                thir::Stmt::Assign(thir::Assign { op, target, value }) => {
                    let target_id = map_expr!(target, New, Ref);
                    let mut value_id = map_expr!(value, New, Owned);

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
                    // Explicitly drop value to be overwritten.
                    builder.push_drop_in_place(target_id);
                    // Actually assign to the stack.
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
                        let cond_id = map_expr!(cond, New, Owned);
                        let next_block_id = if i + 1 == choices.len() && r#else.is_none() {
                            end_block_id
                        } else {
                            builder.create_block()
                        };
                        // If the condition is false, skip its 'then' block.
                        let body_block_id = builder.create_block();
                        builder.cond_jump_to(cond_id, body_block_id, next_block_id);
                        self.map_scope(then, loop_block_ids, Scope::new(Some(&scope)), builder);
                        builder.push_jump(end_block_id, next_block_id);
                    }
                    if let Some(r#else) = r#else {
                        self.map_scope(r#else, loop_block_ids, Scope::new(Some(&scope)), builder);
                        builder.jump_to(end_block_id);
                    }
                }
                thir::Stmt::Match(thir::Match { expr, arms }) => {
                    let expr_id = map_expr!(expr, New, Owned);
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
                                let mut scope = Scope::new(Some(&scope));
                                if let Some((var_id, _)) = payload {
                                    let local_id =
                                        builder.push_op(Op::GetPayload(expr_id), To(*var_id));
                                    scope.drop_locals.push(local_id);
                                }
                                self.map_scope(body, loop_block_ids, scope, builder);
                                builder.push_jump(end_block_id, next_block_id);
                            }
                        }
                    }
                    builder.push_drop(expr_id);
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
                    let iterable_id = map_expr!(iter, New, Owned);
                    let iterator_id = builder.push_op(Op::IntoIter(iterable_id), New);
                    let next_block_id = builder.create_block();
                    builder.jump_to(next_block_id);
                    // Next block
                    let mut scope = Scope::new(Some(&scope));
                    let var_id = builder.push_constant(Constant::Nothing, To(*var_id));
                    scope.drop_locals.push(var_id);
                    let cond_id = builder.push_op(
                        Op::Next {
                            target: var_id,
                            iter: iterator_id,
                        },
                        New,
                    );
                    let body_block_id = builder.create_block();
                    builder.cond_jump_to(cond_id, body_block_id, end_block_id);
                    // Body block
                    self.map_scope(body, Some((next_block_id, end_block_id)), scope, builder);
                    builder.push_jump(next_block_id, end_block_id);
                    builder.push_drop(iterable_id);
                }
                thir::Stmt::While(thir::While { cond, body }) => {
                    // blocks:
                    // - cond -> body/end
                    // - body -> cond
                    let end_block_id = builder.create_block();
                    let cond_block_id = builder.create_block();
                    builder.jump_to(cond_block_id);
                    // Cond block
                    let cond_id = map_expr!(cond, New, Owned);
                    let body_block_id = builder.create_block();
                    builder.cond_jump_to(cond_id, body_block_id, end_block_id);
                    // Body block
                    self.map_scope(
                        body,
                        Some((cond_block_id, end_block_id)),
                        Scope::new(Some(&scope)),
                        builder,
                    );
                    builder.push_jump(cond_block_id, end_block_id);
                }
                thir::Stmt::Loop(thir::Loop { body }) => {
                    // blocks:
                    // - body -> body/end
                    let end_block_id = builder.create_block();
                    let body_block_id = builder.create_block();
                    builder.jump_to(body_block_id);
                    // Body block
                    self.map_scope(
                        body,
                        Some((body_block_id, end_block_id)),
                        Scope::new(Some(&scope)),
                        builder,
                    );
                    builder.push_jump(body_block_id, end_block_id);
                }
                thir::Stmt::Break(span) => match loop_block_ids {
                    Some((_, break_block_id)) => {
                        builder.push_drops(&scope.drop_locals);
                        builder.finish_block(Branch::Jump(break_block_id));
                        // TODO: warn for unreachable code if there are stmts after this 'break'
                        return;
                    }
                    None => {
                        self.errors
                            .add("'break' may only be used inside of a loop.", *span);
                    }
                },
                thir::Stmt::Continue(span) => match loop_block_ids {
                    Some((continue_block_id, _)) => {
                        builder.push_drops(&scope.drop_locals);
                        builder.finish_block(Branch::Jump(continue_block_id));
                        // TODO: warn for unreachable code if there are stmts after this 'continue'
                        return;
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
                        let value_id = map_expr!(value, New, Owned);
                        let _ = builder.push_op(
                            Op::Assign {
                                target: target_id,
                                value: value_id,
                            },
                            New,
                        );
                    }
                    // Drop values in the current scope and in parent scopes.
                    let mut current_scope = Some(&scope);
                    while let Some(scope) = current_scope {
                        builder.push_drops(&scope.drop_locals);
                        current_scope = scope.parent;
                    }
                    builder.finish_block(Branch::Return);
                    // TODO: warn for unreachable code if there are stmts after this 'return'
                    return;
                }
            }
        }
        builder.push_drops(&scope.drop_locals);
    }

    fn map_expr<'thir>(
        &mut self,
        expr: &'thir thir::Expr,
        target: Target,
        ownership: Ownership,
        builder: &mut FuncBuilder,
    ) -> LocalId {
        // Macro to get around borrowing rules.
        macro_rules! map {
            ($expr:expr) => {
                self.map_expr(&$expr.0, New, Owned, builder)
            };
        }
        // Closure for concisely passing common parameters.
        let mut map = |arg: &thir::SpannedExpr| map!(arg);
        match expr {
            thir::Expr::Binary(thir::Binary { op, left, right }) => {
                let left_id = map(left);
                let right_id = map(right);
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
                let expr_id = map(expr);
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
                let arg_ids = args.iter().map(map).collect();
                builder.push_op(
                    Op::Call {
                        func_id: *func_id,
                        args: arg_ids,
                    },
                    target,
                )
            }
            thir::Expr::Var(var) => {
                if var.is_ref_param {
                    let local_id = var_to_local(var.id);
                    match ownership {
                        // Technically not "New", but "New" just means that it shouldn't
                        // overwrite an existing local.
                        Ref if target == New => local_id,
                        // Wanting a ref and having a ref is only possible when calling a
                        // function that takes a ref as argument, and they always use target == New.
                        Ref => unreachable!(),
                        DontCare | Owned => builder.push_op(Op::Copy(local_id), target),
                    }
                } else {
                    let ptr_target = match ownership {
                        DontCare | Ref => target,
                        Owned => New,
                    };
                    let local_id =
                        builder.push_op(Op::PointToLocal(var_to_local(var.id)), ptr_target);
                    match ownership {
                        DontCare | Ref => local_id,
                        Owned => builder.push_op(Op::Copy(local_id), target),
                    }
                }
            }
            thir::Expr::Int(int) => builder.push_constant(Constant::Int(*int), target),
            thir::Expr::Bool(bool) => builder.push_constant(Constant::Bool(*bool), target),
            thir::Expr::String(string) => builder.push_string(*string, target),
            thir::Expr::Char(char) => builder.push_constant(Constant::Char(*char), target),
            thir::Expr::Range(thir::Range { start, end }) => {
                let start = map(start);
                let end = map(end);
                builder.push_op(Op::Range { start, end }, target)
            }
            thir::Expr::EmptyList(_) => builder.push_op(Op::List(Vec::new()), target),
            thir::Expr::List(thir::List { elements }) => {
                let elements = elements.iter().map(map).collect();
                builder.push_op(Op::List(elements), target)
            }
            thir::Expr::EmptyMap(_) => builder.push_op(Op::Map(Vec::new()), target),
            thir::Expr::Map(thir::Map { pairs }) => {
                let pairs = pairs
                    .iter()
                    .map(|pair| Pair {
                        key: map(&pair.key),
                        value: map(&pair.value),
                    })
                    .collect();
                builder.push_op(Op::Map(pairs), target)
            }
            thir::Expr::Index(thir::Index { collection, index }) => {
                let collection = self.map_expr(&collection.0, New, Ref, builder);
                let index = map!(index);
                let index_target = match ownership {
                    DontCare | Ref => target,
                    Owned => New,
                };
                let local_id =
                    builder.push_op(Op::PointToIndex { collection, index }, index_target);
                match ownership {
                    DontCare | Ref => local_id,
                    Owned => builder.push_op(Op::Copy(local_id), target),
                }
            }
            thir::Expr::Member(thir::Member {
                type_id: _,
                field_index,
                expr,
                member: _,
            }) => {
                debug_assert_ne!(*field_index, usize::MAX, "Unset field_index reached MIR");
                let expr_id = self.map_expr(&expr.0, New, Ref, builder);
                let field_target = match ownership {
                    DontCare | Ref => target,
                    Owned => New,
                };
                let local_id = builder.push_op(
                    Op::PointToField {
                        expr: expr_id,
                        field_index: *field_index,
                    },
                    field_target,
                );
                match ownership {
                    DontCare | Ref => local_id,
                    Owned => builder.push_op(Op::Copy(local_id), target),
                }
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
                        payload: payload.as_ref().map(|payload| map(payload)),
                    },
                );
                let fields = fields.iter().map(|field| map(&field.value)).collect();
                builder.push_op(
                    Op::EnumStruct {
                        type_id: *type_id,
                        variant,
                        fields,
                    },
                    target,
                )
            }
            thir::Expr::FormatString(thir::FormatString { segments, end_text }) => {
                let mut args = Vec::with_capacity(2 * segments.len() + 1);
                for (text, expr) in segments {
                    args.push(builder.push_string(text.0, New));
                    args.push(self.map_expr(&expr.0, New, DontCare, builder));
                }
                if !end_text.0.is_empty() {
                    args.push(builder.push_string(end_text.0, New));
                }
                builder.push_op(Op::Format { args }, target)
            }
            thir::Expr::Global(id) => builder.push_op(Op::Global(*id), target),
            thir::Expr::Builtin(builtin) => self.map_builtin(builtin, target, builder),
            thir::Expr::Unknown => {
                unreachable!("Found typed_hir::Expr::Unknown while trying to construct MIR")
            }
        }
    }

    fn map_builtin<'thir>(
        &mut self,
        builtin: &'thir thir::Builtin,
        target: Target,
        builder: &mut FuncBuilder,
    ) -> LocalId {
        let mut map = |arg: &thir::SpannedExpr, ownership: Ownership| {
            self.map_expr(&arg.0, New, ownership, builder)
        };
        let op = match builtin {
            thir::Builtin::Print { args, newline } => Op::Print {
                args: args.iter().map(|arg| map(arg, DontCare)).collect(),
                newline: *newline,
            },
            thir::Builtin::Len { collection } => Op::Len(map(collection, DontCare)),
            thir::Builtin::Contains { collection, key } => Op::Contains {
                collection: map(collection, DontCare),
                key: map(key, Owned),
            },
            thir::Builtin::Push { list, value } => Op::Push {
                list: map(list, Ref),
                value: map(value, Owned),
            },
            thir::Builtin::Insert {
                map: map_,
                key,
                value,
            } => Op::Insert {
                map: map(map_, Ref),
                key: map(key, Owned),
                value: map(value, Owned),
            },
            thir::Builtin::RemoveAt { list, index } => Op::RemoveAt {
                list: map(list, Ref),
                index: map(index, Owned),
            },
            thir::Builtin::ProjectDir => Op::ProjectDir {
                path: self.project_dir.clone(),
            },
            thir::Builtin::Nothing => Op::Nothing,
            thir::Builtin::ToChar(value) => Op::ToChar(map(value, Owned)),
            thir::Builtin::ToInt(value) => Op::ToInt(map(value, Owned)),
            thir::Builtin::CType(c_type) => Op::Constant(Constant::CType(c_type.clone())),
            thir::Builtin::CStructType { fields } => Op::CStructType {
                fields: map(fields, Owned),
            },
            thir::Builtin::ToC { value, c_type } => Op::ToC {
                value: map(value, Owned),
                c_type: c_type.clone(),
            },
            thir::Builtin::FromC { value, c_type } => Op::FromC {
                value: map(value, Owned),
                c_type: c_type.clone(),
            },
            thir::Builtin::CGetField { value, field_index } => Op::CGetField {
                value: map(value, DontCare),
                field_index: map(field_index, Owned),
            },
            thir::Builtin::DllOpen { path } => Op::DllOpen {
                path: map(path, DontCare),
            },
            thir::Builtin::DllGetFunc {
                dll,
                name,
                arg_types,
                return_type,
            } => Op::DllGetFunc {
                dll: map(dll, DontCare),
                name: map(name, Owned),
                arg_types: map(arg_types, Owned),
                return_type: map(return_type, Owned),
            },
            thir::Builtin::DllCall { dll_func, arg_list } => Op::DllCall {
                dll_func: map(dll_func, DontCare),
                arg_list: map(arg_list, Owned),
            },
        };
        builder.push_op(op, target)
    }
}

fn var_to_local(var_id: thir::VarId) -> LocalId {
    // The first LocalId is always the return value, followed by variable declarations.
    LocalId(1 + var_id.get())
}
