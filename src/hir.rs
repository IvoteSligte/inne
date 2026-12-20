use std::{
    collections::{HashMap, HashSet},
    num::IntErrorKind,
};

use crate::{
    Ast, Context, Error, Errors, Package, SourceId, Span, Spanned, StringSegment, SymbolId, ast,
    is_root_module_path, mir, util::write_comma_separated, value::Int,
};

pub use crate::ast::{AssignOp, BinaryOp, Name, UnaryOp};

mod cycle;
mod display;

use cycle::{CycleChecker, DefId, add_cycle_errors};
pub(crate) use display::Display;

// TODO: warn if expression used as statement does not have any side-effects
// TODO: warn for unused expression return value
// TODO: warn for unused functions and types
// TODO: error message context for variable accessed from a different scope

macros::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub VarId with Display
}
macros::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub GlobalId with Display
}
macros::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub FuncId with Display
}

impl VarId {
    pub const UNKNOWN: Self = Self(usize::MAX);
}

impl FuncId {
    pub const UNKNOWN: Self = Self(usize::MAX);
    pub const PRINT: Self = Self(usize::MAX - 1);
    pub const LEN: Self = Self(usize::MAX - 2);
    pub const CONTAINS: Self = Self(usize::MAX - 3);
    pub const PUSH: Self = Self(usize::MAX - 4);
    pub const REMOVE_AT: Self = Self(usize::MAX - 5);

    pub const fn is_builtin(&self) -> bool {
        // Assumes that REMOVE_AT is the builtin with the lowest internal value.
        self.get() >= Self::REMOVE_AT.get()
    }
}

#[derive(Clone)]
pub struct Hir {
    // funcs and types are ordered by their IDs (VarId, FuncId, TypeId)
    pub funcs: Vec<Func>,
    pub types: Vec<TypeDef>,
    pub globals: Vec<Global>,
    pub dependency_start_funcs: Vec<mir::Func>,
    pub main_func_id: FuncId,
}

#[derive(Clone)]
pub enum Stmt {
    VarDef(VarDef),
    Expr(SpannedExpr),
    Assign(Assign),
    If(If),
    Match(Match),
    For(For),
    While(While),
    Loop(Loop),
    Break(Span),
    Continue(Span),
    Return(Spanned<Option<SpannedExpr>>),
}

pub type Block = Vec<Stmt>;

#[derive(Clone)]
pub struct Func {
    pub id: FuncId,
    pub source_id: SourceId,
    pub name: Name,
    pub generics: Vec<Name>,
    pub params: Vec<Param>,
    pub return_type: Option<Spanned<Type>>,
    pub num_locals: usize,
    pub body: FuncBody,
}

#[derive(Clone)]
pub enum FuncBody {
    Normal(Block),
    Compiled(mir::Func),
}

#[derive(Clone)]
pub struct Param {
    pub var_id: VarId,
    pub name: Name,
    pub r#type: Spanned<Type>,
}

#[derive(Clone)]
pub struct Global {
    pub id: GlobalId,
    pub source_id: SourceId,
    pub name: Name,
    pub value: GlobalValue,
    /// Only set in Typed-HIR unless this global is from a compiled dependency
    pub r#type: Type,
}

#[derive(Clone)]
pub enum GlobalValue {
    Normal(Spanned<Expr>),
    /// Compiled globals have their values set in the %init function,
    /// so they have no normal body.
    Compiled,
}

const NOTHING_RETURN_TYPE: Spanned<Type> = (
    Type::Nothing,
    Span {
        start: 0,
        end: 0,
        source_id: SourceId::DEFAULT,
    },
);

impl Func {
    pub fn into_parts(&self) -> (FuncSignature<'_>, &FuncBody) {
        (
            FuncSignature {
                name: self.name,
                generics: self.generics.as_slice(),
                params: self.params.as_slice(),
                return_type: self.return_type.as_ref().unwrap_or(&NOTHING_RETURN_TYPE),
                num_locals: self.num_locals,
            },
            &self.body,
        )
    }

    pub fn into_parts_mut(&mut self) -> (FuncSignature<'_>, &mut FuncBody) {
        (
            FuncSignature {
                name: self.name,
                generics: self.generics.as_slice(),
                params: self.params.as_slice(),
                return_type: self.return_type.as_ref().unwrap_or(&NOTHING_RETURN_TYPE),
                num_locals: self.num_locals,
            },
            &mut self.body,
        )
    }
}

#[derive(Clone)]
pub struct FuncSignature<'hir> {
    pub name: Name,
    pub generics: &'hir [Name],
    pub params: &'hir [Param],
    pub return_type: &'hir Spanned<Type>,
    pub num_locals: usize,
}

#[derive(Debug, Clone)]
pub enum TypeDef {
    Struct(Struct),
    Enum(Enum),
}

macro_rules! get_field {
    ($self:expr, $field:ident) => {
        match $self {
            TypeDef::Struct(r#struct) => r#struct.$field,
            TypeDef::Enum(r#enum) => r#enum.$field,
        }
    };
}

impl TypeDef {
    pub fn source_id(&self) -> SourceId {
        get_field!(self, source_id)
    }

    pub fn id(&self) -> TypeId {
        get_field!(self, id)
    }

    pub fn name(&self) -> Name {
        get_field!(self, name)
    }

    pub fn generics(&self) -> &[Name] {
        match self {
            TypeDef::Struct(r#struct) => &r#struct.generics,
            TypeDef::Enum(r#enum) => &r#enum.generics,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Struct {
    pub id: TypeId,
    pub source_id: SourceId,
    pub name: Name,
    pub generics: Vec<Name>,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: Name,
    pub r#type: Spanned<Type>,
}

#[derive(Debug, Clone)]
pub struct Enum {
    pub id: TypeId,
    pub source_id: SourceId,
    pub name: Name,
    pub generics: Vec<Name>,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub name: Name,
    pub payload: Option<Spanned<Type>>,
}

macros::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub TypeId with Display
}
macros::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub GenericId with Display
}

impl TypeId {
    pub const UNKNOWN: Self = Self(usize::MAX);
}

// TODO: make cheaper to clone with Rc's
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Nothing,
    Int,
    // TODO: Float
    Bool,
    Char,
    Range,
    Ref(Box<Self>),
    List(Box<Self>),
    Map {
        key: Box<Self>,
        value: Box<Self>,
    },
    Named {
        id: TypeId,
        generics: Vec<Self>,
    },
    Generic(GenericId),
    /// Value of a generic that is not used by an enum variant.
    UnknownGeneric,
}

impl Type {
    pub const UNKNOWN: Self = Self::Named {
        id: TypeId::UNKNOWN,
        generics: Vec::new(),
    };

    pub fn string() -> Self {
        Self::List(Box::new(Self::Char))
    }

    pub fn wrap_ref(self) -> Self {
        Self::Ref(Box::new(self))
    }

    pub fn is_known(&self) -> bool {
        *self != Self::UNKNOWN && *self != Self::UnknownGeneric
    }

    pub fn is_ref(&self) -> bool {
        matches!(self, Self::Ref(_))
    }

    /// Assumes `self` is a [Type::Ref].
    pub fn unref(self) -> Type {
        match self {
            Self::Ref(r#type) => *r#type,
            _ => unreachable!(),
        }
    }

    pub fn or<'a>(&'a self, other: &'a Self) -> &'a Self {
        if self.is_known() { self } else { other }
    }

    pub fn with_generics(&self, generics: &[Self]) -> Self {
        use Type::*;

        match self {
            Nothing | Int | Bool | Char | Range | UnknownGeneric => self.clone(),
            Ref(value) => Ref(Box::new(value.with_generics(generics))),
            List(element) => List(Box::new(element.with_generics(generics))),
            Map { key, value } => Map {
                key: Box::new(key.with_generics(generics)),
                value: Box::new(value.with_generics(generics)),
            },
            Named { id, generics } => Named {
                id: *id,
                generics: generics
                    .iter()
                    .map(|r#type| r#type.with_generics(generics))
                    .collect(),
            },
            Generic(generic_id) => generics[generic_id.get()].clone(),
        }
    }
}

#[derive(Clone)]
pub struct VarDef {
    pub id: VarId,
    pub name: Name,
    pub value: SpannedExpr,
}

#[derive(Clone)]
pub enum Expr {
    Binary(Binary),
    Unary(Unary),
    Call(Call),
    EmptyList(EmptyList),
    List(List),
    EmptyMap(EmptyMap),
    Map(Map),
    StructLiteral(StructLiteral),
    VariantLiteral(VariantLiteral),
    Index(Index),
    Member(Member),
    Range(Range),
    Var(VarId),
    Global(GlobalId),
    /// Only for Typed-HIR
    VarRef(VarId),
    Int(Int),
    Bool(bool),
    Char(char),
    String(StringSegment),
    FormatString(FormatString),
    /// Only for Typed-HIR
    Deref(Box<Self>),
    /// Only for Typed-HIR
    Copy(Box<Self>),
}

impl Expr {
    pub(crate) fn wrap_in_place(&mut self, wrap: impl FnOnce(Box<Self>) -> Self) {
        const TEMP: Expr = Expr::Bool(false);
        *self = wrap(Box::new(std::mem::replace(self, TEMP)));
    }
}

pub type SpannedExpr = Spanned<Expr>;

#[derive(Clone)]
pub struct Binary {
    pub op: Spanned<BinaryOp>,
    pub left: Box<SpannedExpr>,
    pub right: Box<SpannedExpr>,
}

#[derive(Clone)]
pub struct Unary {
    pub op: Spanned<UnaryOp>,
    pub expr: Box<SpannedExpr>,
}

#[derive(Clone)]
pub struct Call {
    pub name: Name,
    pub func_id: FuncId,
    pub args: Vec<SpannedExpr>,
}

#[derive(Clone)]
pub struct EmptyList {
    pub element_type: Spanned<Type>,
}

#[derive(Clone)]
pub struct List {
    pub elements: Vec<SpannedExpr>,
}

#[derive(Clone)]
pub struct EmptyMap {
    pub key_type: Spanned<Type>,
    pub value_type: Spanned<Type>,
}

#[derive(Clone)]
pub struct Map {
    pub pairs: Vec<Pair>,
}

#[derive(Clone)]
pub struct StructLiteral {
    pub type_id: TypeId,
    pub name: Name,
    /// Fields are in the same order as in the struct definition.
    pub fields: Vec<FieldLiteral>,
}

#[derive(Clone)]
pub struct FieldLiteral {
    pub name: Name,
    pub value: SpannedExpr,
}

#[derive(Clone)]
pub struct VariantLiteral {
    pub type_id: TypeId,
    pub variant_index: usize,
    pub enum_name: Name,
    pub name: Name,
    pub payload: Option<Box<SpannedExpr>>,
}

#[derive(Clone)]
pub struct Pair {
    pub key: SpannedExpr,
    pub value: SpannedExpr,
}

#[derive(Clone)]
pub struct Index {
    pub expr: Box<SpannedExpr>,
    pub index: Box<SpannedExpr>,
}

#[derive(Clone)]
pub struct Member {
    /// Set in Typed-HIR stage.
    pub type_id: TypeId,
    /// Set in Typed-HIR stage.
    pub field_index: usize,

    pub expr: Box<SpannedExpr>,
    pub member: Name,
}

#[derive(Clone)]
pub struct Range {
    pub start: Box<SpannedExpr>,
    pub end: Box<SpannedExpr>,
}

#[derive(Clone)]
pub struct FormatString {
    pub segments: Vec<(Spanned<StringSegment>, SpannedExpr)>,
    pub end_text: Spanned<StringSegment>,
}

#[derive(Clone)]
pub struct Assign {
    pub op: Spanned<AssignOp>,
    pub target: SpannedExpr,
    pub value: SpannedExpr,
}

#[derive(Clone)]
pub struct If {
    /// Conditions and associated blocks to be evaluated in order.
    /// Originally an if-else chain.
    pub choices: Vec<Choice>,
    pub r#else: Option<Block>,
}

#[derive(Clone)]
pub struct Choice {
    pub cond: SpannedExpr,
    pub then: Block,
}

#[derive(Clone)]
pub struct Match {
    pub expr: SpannedExpr,
    pub arms: Vec<MatchArm>,
}

#[derive(Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Block,
}

#[derive(Clone)]
pub enum Pattern {
    Variant {
        variant_index: usize,
        name: Name,
        payload: Option<(VarId, Name)>,
    },
}

#[derive(Clone)]
pub struct For {
    /// ID of the for-loop iteration variable.
    pub var_id: VarId,
    pub var: Name,
    pub iter: SpannedExpr,
    pub body: Block,
}

#[derive(Clone)]
pub struct While {
    pub cond: SpannedExpr,
    pub body: Block,
}

#[derive(Clone)]
pub struct Loop {
    pub body: Block,
}

/// Assumes that `modules` contains only paths with the `.inne` extension,
/// that `modules` does not contain a module with the same path as the root,
/// and that no two modules have the same path.
///
/// Paths should be valid UTF-8.
pub fn construct_hir<'ast>(
    ctx: &mut Context,
    modules: impl IntoIterator<Item = (SourceId, &'ast Ast)>,
    dependencies: &[Package],
) -> (Option<Hir>, Vec<Error>) {
    Constructor::map_ast_project(ctx, modules, dependencies)
}

/// Maps a name to its ID and the definition's name's span.
pub type FuncMap = HashMap<SymbolId, (FuncId, Span)>;
/// Maps a name to its ID, the definition's name's span, and its number of generics.
pub type TypeMap = HashMap<SymbolId, (TypeId, Span, usize)>;
/// Maps a name to its ID and the definition's name's span.
pub type GlobalMap = HashMap<SymbolId, (GlobalId, Span)>;

pub struct Module<'ast> {
    path: String,
    source_id: SourceId,
    stmts: &'ast [ast::Stmt],
    /// `true` if this module is the root of its project.
    /// This is also `true` for dependencies' roots.
    is_root: bool,
    is_dependency: bool,
    func_map: FuncMap,
    type_map: TypeMap,
    global_map: GlobalMap,
}

impl<'ast> Module<'ast> {
    pub fn new(source_id: SourceId, ast: &'ast Ast) -> Self {
        let (path, is_root) = Self::module_path_from_source(source_id);
        Self {
            is_root,
            is_dependency: false,
            path,
            source_id,
            stmts: &ast.stmts,
            func_map: FuncMap::new(),
            type_map: TypeMap::new(),
            global_map: GlobalMap::new(),
        }
    }

    pub fn new_dependency(
        source_id: SourceId,
        func_map: FuncMap,
        type_map: TypeMap,
        global_map: GlobalMap,
    ) -> Self {
        let (path, is_root) = Self::module_path_from_source(source_id);
        Self {
            is_root,
            is_dependency: true,
            path,
            source_id,
            stmts: &[],
            func_map,
            type_map,
            global_map,
        }
    }

    /// True if this module is the root of the current project.
    pub const fn is_main_root(&self) -> bool {
        self.is_root && !self.is_dependency
    }

    fn module_path_from_source(source_id: SourceId) -> (String, bool) {
        // TODO: add source_id.module_path()
        let path = source_id.with(|source| crate::strip_extension(&source.path).to_string());
        let is_root = is_root_module_path(&path);
        (path, is_root)
    }
}

struct Constructor<'ast> {
    // -- Outputs --
    funcs: Vec<Func>,
    types: Vec<TypeDef>,
    globals: Vec<Global>,
    next_func_index: usize,
    next_type_index: usize,
    next_global_index: usize,
    main_func_id: FuncId,
    errors: Errors,

    // -- Temporaries --
    modules: Vec<Module<'ast>>,
    // ---- For the current module ----
    source_id: SourceId,
    func_map: FuncMap,
    type_map: TypeMap,
    global_map: GlobalMap,

    /// Spans of variables defined in the current function.
    local_spans: Vec<Span>,

    generics: &'ast [Name],
    used_generics: Vec<bool>,
    scopes: Vec<HashMap<SymbolId, Spanned<VarId>>>,
    cycle_checker: CycleChecker,
}

impl<'ast> Constructor<'ast> {
    /// Assumes that `modules` contains only files with the `.inne` extension,
    /// that `modules` contains exactly one module with the path `main` (the root),
    /// and that no two modules have the same path.
    ///
    /// Paths should be valid UTF-8.
    #[must_use]
    pub fn map_ast_project(
        ctx: &mut Context,
        modules: impl IntoIterator<Item = (SourceId, &'ast Ast)>,
        dependencies: &[Package],
    ) -> (Option<Hir>, Vec<Error>) {
        let mut modules = ctx.with(|| {
            modules
                .into_iter()
                .map(|(source, ast)| Module::new(source, ast))
                .collect::<Vec<_>>()
        });
        // Sort by 'is_dependency' so imports always try dependencies first.
        modules.sort_by_key(|module| module.is_dependency);
        debug_assert!(
            modules
                .iter()
                .map(|module| &module.path)
                .collect::<HashSet<_>>()
                .len()
                == modules.len(),
            "Every module must have a unique path."
        );
        debug_assert!(
            modules.iter().filter(|module| module.is_root).count() == 1,
            "Exactly one root module must exist. Modules: {:#?}",
            modules
                .iter()
                .map(|module| &module.path)
                .collect::<Vec<_>>()
        );
        let mut funcs = Vec::new();
        let mut types = Vec::new();
        let mut globals = Vec::new();
        let mut dependency_start_funcs = Vec::with_capacity(dependencies.len());
        for package in dependencies {
            package.append_to_hir(
                ctx,
                &mut modules,
                &mut funcs,
                &mut types,
                &mut globals,
                &mut dependency_start_funcs,
            );
        }
        let mut cycle_checker = CycleChecker::new();
        for func in &funcs {
            cycle_checker.add_def(DefId::Func(func.id));
        }
        for global in &globals {
            cycle_checker.add_def(DefId::Global(global.id));
        }
        let mut _self = Self {
            next_func_index: funcs.len(),
            next_type_index: types.len(),
            next_global_index: globals.len(),
            modules,
            funcs,
            types,
            globals,
            main_func_id: FuncId::UNKNOWN,
            errors: Errors::new(),
            source_id: SourceId::DEFAULT,
            func_map: FuncMap::new(),
            type_map: TypeMap::new(),
            global_map: GlobalMap::new(),
            local_spans: Vec::new(),
            generics: &[],
            used_generics: Vec::new(),
            scopes: Vec::new(),
            cycle_checker,
        };
        ctx.with(|| {
            for i in 0.._self.modules.len() {
                _self.add_module_decls(i);
            }
            for i in 0.._self.modules.len() {
                _self.add_module_imports(i);
            }
            for i in 0.._self.modules.len() {
                _self.add_module_type_defs(i);
            }
            for i in 0.._self.modules.len() {
                _self.map_module_stmts(i);
            }
            let (ordering, cycles) = _self
                .cycle_checker
                .into_canonical_ordering(&_self.funcs, &_self.globals);
            if cycles.is_empty() {
                reorder_globals(&mut _self.funcs, &mut _self.globals, &ordering);
            } else {
                add_cycle_errors(&mut _self.errors, &_self.funcs, &_self.globals, cycles);
            }
            let errors = _self.errors.into_inner();
            debug_assert_ne!(_self.main_func_id, FuncId::UNKNOWN);
            (
                errors.is_empty().then_some(Hir {
                    funcs: _self.funcs,
                    types: _self.types,
                    globals: _self.globals,
                    dependency_start_funcs,
                    main_func_id: _self.main_func_id,
                }),
                errors,
            )
        })
    }

    /// Registers function and type declarations for a module.
    /// This should be called before `Self::add_module_imports`.
    fn add_module_decls(&mut self, index: usize) {
        debug_assert!(self.func_map.is_empty());
        debug_assert!(self.type_map.is_empty());
        debug_assert!(self.global_map.is_empty());
        debug_assert!(self.scopes.is_empty());
        self.swap_with_module(index);
        let Module {
            stmts,
            source_id,
            is_root,
            ..
        } = self.modules[index];

        for stmt in stmts {
            match stmt {
                ast::Stmt::Func(ast::Func { name, .. }) => {
                    if let Some(&(_, prev_func_span)) = self.func_map.get(&name.0) {
                        self.errors.add_with_context(
                            format!(
                                "Function '{}' was already defined. Functions must have unique names.",
                                name.0
                            ),
                            name.1,
                            "Previously defined here:",
                            prev_func_span,
                        );
                    } else {
                        let id = FuncId(self.next_func_index);
                        self.next_func_index += 1;
                        self.func_map.insert(name.0, (id, name.1));
                    }
                }
                ast::Stmt::Struct(ast::Struct { name, generics, .. }) => {
                    self.add_type_to_map(*name, generics.len());
                }
                ast::Stmt::Enum(ast::Enum { name, generics, .. }) => {
                    self.add_type_to_map(*name, generics.len());
                }
                ast::Stmt::Global(ast::Global { name, .. }) => {
                    if let Some(&(_, prev_global_span)) = self.global_map.get(&name.0) {
                        self.errors.add_with_context(
                            format!(
                                "Global '{}' was already defined. Globals must have unique names.",
                                name.0
                            ),
                            name.1,
                            "Previously defined here:",
                            prev_global_span,
                        );
                    } else {
                        let id = GlobalId(self.next_global_index);
                        self.next_global_index += 1;
                        self.global_map.insert(name.0, (id, name.1));
                    }
                }
                _ if !is_root => {
                    // TODO: better span
                    self.errors.add(
                        format!(
                            "In files other than 'main.inne', only function, struct, enum, and global definitions are allowed.",
                        ),
                        Span::new(0, 0, source_id),
                    );
                }
                _ => {}
            }
        }
        if self.modules[index].is_main_root() {
            // The %main function is added to self.funcs when the main module
            // has been analyzed, and its ID should be calculated at the same time
            // to keep IDs and self.funcs indices consistent.
            let id = FuncId(self.next_func_index);
            self.next_func_index += 1;
            self.main_func_id = id;
        }
        debug_assert!(self.modules[index].func_map.is_empty());
        debug_assert!(self.modules[index].type_map.is_empty());
        self.swap_with_module(index);
    }

    /// This should be called before `Self::add_module_type_defs`.
    fn add_module_imports(&mut self, index: usize) {
        self.swap_with_module(index);

        let Module { stmts, .. } = self.modules[index];
        // NOTE: once nested folders are supported, then there will be two paths
        //       for submodules of the current module: 'parent/' and 'parent/module/'
        let current_path = crate::module_path_parent(&self.modules[index].path).unwrap_or("");

        // Process imports.
        for stmt in stmts {
            let ast::Stmt::Import(ast::Import { path }) = stmt else {
                continue;
            };
            debug_assert!(path.0.len() > 0);
            if path.0.len() == 1 {
                self.errors.add(
                    "All imports must be of the form 'import module::item' or 'import module::submodule::item', etc.",
                    path.1,
                );
                continue;
            }
            let (item_name, module_path_segments) = path.0.split_last().unwrap();
            match self.find_module(current_path, module_path_segments) {
                Ok(module) => {
                    if let Some(func) = module.func_map.get(&item_name.0) {
                        self.func_map.insert(item_name.0, *func);
                        continue;
                    }
                    if let Some(r#type) = module.type_map.get(&item_name.0) {
                        self.type_map.insert(item_name.0, *r#type);
                        continue;
                    }
                    if let Some(global) = module.global_map.get(&item_name.0) {
                        self.global_map.insert(item_name.0, *global);
                        continue;
                    }
                    self.errors.add(
                        format!(
                            "No function, type, or global with the name '{}' found in '{}'",
                            item_name.0, module.path
                        ),
                        item_name.1,
                    );
                    // TODO: register the item in an 'unknown_set' and use that to suppress errors related to unknown definitions
                    continue;
                }
                Err(invalid_module_name) => {
                    self.errors.add(
                        format!("Could not find a module named '{}'.", invalid_module_name.0),
                        invalid_module_name.1,
                    );
                    continue;
                }
            }
        }
        self.swap_with_module(index);
    }

    /// Adds type definitions in a module to the global list of types.
    /// This needs to be done before statements are processed because `StructLiteral`
    /// and `VariantLiteral` both need access to the type definition bodies.
    ///
    /// This should be called before `Self::map_module_stmts`.
    fn add_module_type_defs(&mut self, index: usize) {
        debug_assert!(self.scopes.is_empty());
        self.swap_with_module(index);

        for stmt in self.modules[index].stmts {
            match stmt {
                ast::Stmt::Struct(ast::Struct {
                    name,
                    generics,
                    fields,
                }) => {
                    for (i, field) in fields.iter().enumerate() {
                        for other_field in &fields[i + 1..] {
                            if field.name.0 == other_field.name.0 {
                                self.errors.add("This field name was already used. Fields must have unique names.", other_field.name.1);
                                break;
                            }
                        }
                    }
                    let (type_id, registered_span, _) = self.type_map[&name.0];
                    let fields = self.with_generics(generics, |_self| {
                        fields
                            .iter()
                            .map(|field| Field {
                                name: field.name,
                                r#type: _self.map_type(&field.r#type),
                            })
                            .collect()
                    });
                    // Only add the first registered type when there are multiple.
                    if name.1 == registered_span {
                        debug_assert_eq!(self.types.len(), type_id.get());
                        self.types.push(TypeDef::Struct(Struct {
                            id: type_id,
                            source_id: self.source_id,
                            name: *name,
                            generics: generics.clone(),
                            fields,
                        }));
                    }
                }
                ast::Stmt::Enum(ast::Enum {
                    name,
                    generics,
                    variants,
                }) => {
                    for (i, variant) in variants.iter().enumerate() {
                        for other_variant in &variants[i + 1..] {
                            if variant.name.0 == other_variant.name.0 {
                                self.errors.add("This variant name was already used. Variants must have unique names.", other_variant.name.1);
                                break;
                            }
                        }
                    }
                    let (type_id, registered_span, _) = self.type_map[&name.0];
                    let variants = self.with_generics(generics, |_self| {
                        variants
                            .iter()
                            .map(|variant| Variant {
                                name: variant.name,
                                payload: variant
                                    .payload
                                    .as_ref()
                                    .map(|payload| _self.map_type(payload)),
                            })
                            .collect()
                    });
                    // Only add the first registered type when there are multiple.
                    if name.1 == registered_span {
                        debug_assert_eq!(self.types.len(), type_id.get());
                        self.types.push(TypeDef::Enum(Enum {
                            id: type_id,
                            source_id: self.source_id,
                            name: *name,
                            generics: generics.clone(),
                            variants,
                        }));
                    }
                }
                _ => {}
            }
        }
        self.swap_with_module(index);
    }

    fn map_module_stmts(&mut self, index: usize) {
        debug_assert!(self.scopes.is_empty());
        self.swap_with_module(index);

        debug_assert!(self.local_spans.is_empty());
        let stmts = self.map_scope(&self.modules[index].stmts);
        if self.modules[index].is_main_root() {
            debug_assert_eq!(self.main_func_id.get(), self.funcs.len());
            self.funcs.push(Func {
                id: self.main_func_id,
                source_id: self.source_id,
                name: (SymbolId::MAIN, Span::entire_source(self.source_id)),
                generics: Vec::new(),
                params: Vec::new(),
                return_type: None,
                num_locals: self.local_spans.len(),
                body: FuncBody::Normal(stmts),
            });
            self.local_spans.clear();
        }

        self.swap_with_module(index);
        self.scopes.clear();
    }

    fn swap_with_module(&mut self, index: usize) {
        std::mem::swap(&mut self.modules[index].func_map, &mut self.func_map);
        std::mem::swap(&mut self.modules[index].type_map, &mut self.type_map);
        std::mem::swap(&mut self.modules[index].global_map, &mut self.global_map);
        std::mem::swap(&mut self.modules[index].source_id, &mut self.source_id);
    }

    fn add_type_to_map(&mut self, name: Name, num_generics: usize) {
        // TODO: error if user defines type with same name as builtin
        //       (unlikely because user-defined types should be PascalCase by convention)
        if let Some(&(_, prev_type_span, _)) = self.type_map.get(&name.0) {
            self.errors.add_with_context(
                format!(
                    "Type '{}' was already defined. Types must have unique names.",
                    name.0
                ),
                name.1,
                "Previously defined here:",
                prev_type_span,
            );
        } else {
            let id = TypeId(self.next_type_index);
            self.next_type_index += 1;
            self.type_map.insert(name.0, (id, name.1, num_generics));
        }
    }

    fn in_scope<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.scopes.push(HashMap::new());
        let value = f(self);
        self.scopes.pop();
        value
    }

    fn with_generics<T>(&mut self, generics: &'ast [Name], f: impl FnOnce(&mut Self) -> T) -> T {
        debug_assert!(self.generics.is_empty());
        self.generics = generics;
        self.used_generics = vec![false; generics.len()];
        let value = f(self);
        for (&generic, &used) in std::iter::zip(self.generics, &self.used_generics) {
            if !used {
                self.errors
                    .add(format!("Unused generic type '{}'", generic.0), generic.1);
            }
        }
        self.generics = &[];
        self.used_generics = Vec::new();
        value
    }

    #[must_use]
    fn map_scope(&mut self, stmts: &'ast [ast::Stmt]) -> Vec<Stmt> {
        self.in_scope(|_self| _self.map_stmts(stmts))
    }

    #[must_use]
    fn map_stmts(&mut self, stmts: &'ast [ast::Stmt]) -> Vec<Stmt> {
        let mut out_stmts = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            match stmt {
                ast::Stmt::Func(ast::Func {
                    name,
                    generics,
                    params,
                    return_type,
                    body,
                }) => {
                    if self.scopes.len() > 1 {
                        // TODO: add outer function (if any) as context
                        self.errors.add(
                            "Functions cannot be defined inside braced blocks or other functions.",
                            name.1,
                        );
                        continue;
                    }
                    for (i, param) in params.iter().enumerate() {
                        for other_param in &params[i + 1..] {
                            if param.name.0 == other_param.name.0 {
                                self.errors.add(
                                    "This parameter name was already used. Parameters must have unique names.",
                                    other_param.name.1,
                                );
                                break;
                            }
                        }
                    }
                    // Get ID of function using previously registered mapping.
                    let (id, registered_span) = self.func_map[&name.0];
                    self.cycle_checker.set_current_def(DefId::Func(id));

                    // Functions cannot access variables in the global scope.
                    let global_scopes = std::mem::take(&mut self.scopes);
                    self.in_scope(|_self| {
                        _self.with_generics(generics, |_self| {
                            let global_vars = std::mem::take(&mut _self.local_spans);
                            let params =
                                params.iter().map(|param| _self.map_param(param)).collect();
                            let return_type =
                                return_type.as_ref().map(|r#type| _self.map_type(&r#type));
                            let body = _self.map_stmts(&body);
                            if name.1 == registered_span {
                                // Only add the function if it is the first function of its name.
                                _self.funcs.push(Func {
                                    id,
                                    name: *name,
                                    source_id: _self.source_id,
                                    generics: generics.clone(),
                                    params,
                                    return_type,
                                    num_locals: _self.local_spans.len(),
                                    body: FuncBody::Normal(body),
                                });
                            }
                            _self.local_spans = global_vars;
                        });
                    });
                    self.scopes = global_scopes;
                    self.cycle_checker.clear_current_def();
                }
                ast::Stmt::Struct(ast::Struct { name, .. })
                | ast::Stmt::Enum(ast::Enum { name, .. }) => {
                    if self.scopes.len() > 1 {
                        // TODO: add outer function (if any) as context
                        self.errors.add(
                            "Types cannot be defined inside braced blocks or functions.",
                            name.1,
                        );
                        continue;
                    }
                }
                ast::Stmt::Import(ast::Import { path }) => {
                    if self.scopes.len() > 1 {
                        // TODO: add outer function (if any) as context
                        self.errors.add(
                            "Imports cannot be used inside braced blocks or functions.",
                            path.1,
                        );
                        continue;
                    }
                }
                ast::Stmt::Global(ast::Global { name, value }) => {
                    if self.scopes.len() > 1 {
                        // TODO: add outer function (if any) as context
                        self.errors.add(
                            "Globals cannot be defined inside braced blocks or functions.",
                            name.1,
                        );
                        continue;
                    }
                    // TODO: force globals to be placed before variable declarations (and other normal statements)
                    //       so that globals cannot depend on variables (which would be a pain for cycle analysis because of mutability)

                    let (id, registered_span) = self.global_map[&name.0];
                    self.cycle_checker.set_current_def(DefId::Global(id));

                    let value = self.map_expr(value);
                    if name.1 == registered_span {
                        // Only add the global if it is the first global of its name.
                        self.globals.push(Global {
                            id,
                            source_id: self.source_id,
                            name: *name,
                            value: GlobalValue::Normal(value),
                            r#type: Type::Nothing, // default
                        });
                    }
                    self.cycle_checker.clear_current_def();
                }
                ast::Stmt::VarDef(ast::VarDef { name, value }) => {
                    let value = self.map_expr(value);
                    // The declaration should be added *after* the value is analyzed,
                    // to prevent cyclic variable definitions.
                    let (id, _) = self.add_local(*name);
                    out_stmts.push(Stmt::VarDef(VarDef {
                        id,
                        name: *name,
                        value,
                    }));
                }
                ast::Stmt::Expr(expr) => {
                    out_stmts.push(Stmt::Expr(self.map_expr(expr)));
                }
                ast::Stmt::Assign(ast::Assign { op, target, value }) => {
                    out_stmts.push(Stmt::Assign(Assign {
                        op: *op,
                        target: self.map_expr(target),
                        value: self.map_expr(value),
                    }));
                }
                ast::Stmt::If(ast::If {
                    cond,
                    then,
                    else_ifs,
                    r#else,
                }) => {
                    let mut choices = vec![Choice {
                        cond: self.map_expr(cond),
                        then: self.map_scope(then),
                    }];
                    choices.extend(else_ifs.iter().map(|(cond, then)| Choice {
                        cond: self.map_expr(cond),
                        then: self.map_scope(then),
                    }));
                    out_stmts.push(Stmt::If(If {
                        choices,
                        r#else: r#else.as_ref().map(|r#else| self.map_scope(r#else)),
                    }))
                }
                ast::Stmt::Match(ast::Match { expr, arms }) => {
                    let expr = self.map_expr(expr);
                    let arms = self.in_scope(|_self| {
                        arms.iter()
                            .map(|ast::MatchArm { pattern, body }| MatchArm {
                                pattern: _self.map_pattern(pattern),
                                body: _self.map_scope(body),
                            })
                            .collect()
                    });
                    out_stmts.push(Stmt::Match(Match { expr, arms }));
                }
                ast::Stmt::For(ast::For { var, iter, body }) => {
                    let iter = self.map_expr(iter);
                    self.in_scope(|_self| {
                        let (var_id, _) = _self.add_local(*var);
                        let body = _self.map_stmts(body);
                        out_stmts.push(Stmt::For(For {
                            var_id,
                            var: *var,
                            iter,
                            body,
                        }));
                    });
                }
                ast::Stmt::While(ast::While { cond, body }) => out_stmts.push(Stmt::While(While {
                    cond: self.map_expr(cond),
                    body: self.map_scope(body),
                })),
                ast::Stmt::Loop(ast::Loop { body }) => out_stmts.push(Stmt::Loop(Loop {
                    body: self.map_scope(body),
                })),
                ast::Stmt::Break(span) => out_stmts.push(Stmt::Break(*span)),
                ast::Stmt::Continue(span) => out_stmts.push(Stmt::Continue(*span)),
                ast::Stmt::Return((value, span)) => {
                    out_stmts.push(Stmt::Return((
                        value.as_ref().map(|value| self.map_expr(value)),
                        *span,
                    )));
                }
            }
        }
        out_stmts
    }

    #[must_use]
    fn map_param(&mut self, param: &'ast ast::Param) -> Param {
        let (var_id, maybe_prev_param_var_id) = self.add_local(param.name);
        if let Some(prev_param_var_id) = maybe_prev_param_var_id {
            self.errors.add_with_context(
                format!(
                    "Parameter '{}' was already defined. Parameters must have unique names.",
                    param.name.0
                ),
                param.name.1,
                format!("Previously defined here:"),
                self.local_spans[prev_param_var_id.get()],
            );
        }
        let (r#type, type_span) = self.map_type(&param.r#type);
        Param {
            var_id,
            name: param.name,
            r#type: match param.reference {
                Some(ref_span) => (Type::Ref(Box::new(r#type)), ref_span.union(type_span)),
                None => (r#type, type_span),
            },
        }
    }

    #[must_use]
    fn map_pattern(&mut self, pattern: &'ast ast::Pattern) -> Pattern {
        match pattern {
            ast::Pattern::Variant { name, payload } => Pattern::Variant {
                // variant_index is determined during type checking.
                variant_index: usize::MAX,
                name: *name,
                payload: payload.map(|name| {
                    let (var_id, _) = self.add_local(name);
                    (var_id, name)
                }),
            },
        }
    }

    #[must_use]
    fn map_expr(&mut self, (expr, span): &'ast ast::SpannedExpr) -> SpannedExpr {
        let expr = match expr {
            ast::Expr::Binary(ast::Binary { op, left, right }) => Expr::Binary(Binary {
                op: *op,
                left: Box::new(self.map_expr(left)),
                right: Box::new(self.map_expr(right)),
            }),
            ast::Expr::Unary(ast::Unary { op, expr }) => Expr::Unary(Unary {
                op: *op,
                expr: Box::new(self.map_expr(expr)),
            }),
            ast::Expr::Call(ast::Call { name, args }) => {
                let func_id = match self.func_map.get(&name.0) {
                    Some((func_id, _)) => *func_id,
                    None if name.0 == SymbolId::PRINT => FuncId::PRINT,
                    None if name.0 == SymbolId::LEN => FuncId::LEN,
                    None if name.0 == SymbolId::CONTAINS => FuncId::CONTAINS,
                    None if name.0 == SymbolId::PUSH => FuncId::PUSH,
                    None if name.0 == SymbolId::REMOVE_AT => FuncId::REMOVE_AT,
                    None => {
                        // TODO: add context if function is defined as variable
                        // TODO: add similarly named functions as context
                        self.errors
                            .add(format!("Unknown function '{}'", name.0), name.1);
                        FuncId::UNKNOWN
                    }
                };
                self.cycle_checker.link_to(DefId::Func(func_id));
                Expr::Call(Call {
                    name: *name,
                    func_id,
                    args: args.iter().map(|elem| self.map_expr(elem)).collect(),
                })
            }
            ast::Expr::EmptyList(ast::EmptyList { element_type }) => Expr::EmptyList(EmptyList {
                element_type: self.map_type(element_type),
            }),
            ast::Expr::List(ast::List { elements }) => Expr::List(List {
                elements: elements.iter().map(|elem| self.map_expr(elem)).collect(),
            }),
            ast::Expr::EmptyMap(ast::EmptyMap {
                key_type,
                value_type,
            }) => Expr::EmptyMap(EmptyMap {
                key_type: self.map_type(key_type),
                value_type: self.map_type(value_type),
            }),
            ast::Expr::Map(ast::Map { pairs }) => Expr::Map(Map {
                pairs: pairs
                    .iter()
                    .map(|pair| Pair {
                        key: self.map_expr(&pair.key),
                        value: self.map_expr(&pair.value),
                    })
                    .collect(),
            }),
            ast::Expr::StructLiteral(ast::StructLiteral { name, fields }) => {
                let mut fields = fields
                    .iter()
                    .map(|ast::FieldLiteral { name, value }| FieldLiteral {
                        name: *name,
                        value: self.map_expr(value),
                    })
                    .collect::<Vec<_>>();
                for (i, field) in fields.iter().enumerate() {
                    for other_field in &fields[i + 1..] {
                        if field.name.0 == other_field.name.0 {
                            self.errors.add_with_context(
                                format!("Field '{}' was already set", field.name.0),
                                field.name.1,
                                "Previously set here:",
                                other_field.name.1,
                            );
                        }
                    }
                }
                let type_id = match self.type_map.get(&name.0) {
                    Some(&(type_id, type_span, _)) => match &self.types[type_id.get()] {
                        TypeDef::Struct(r#struct) => {
                            for type_field in &r#struct.fields {
                                if !fields
                                    .iter()
                                    .find(|field| field.name.0 == type_field.name.0)
                                    .is_some()
                                {
                                    self.errors.add(
                                        format!("Missing field '{}'", type_field.name.0),
                                        name.1,
                                    );
                                }
                            }
                            fields.sort_by_cached_key(|field| {
                                match r#struct
                                    .fields
                                    .iter()
                                    .position(|type_field| field.name.0 == type_field.name.0)
                                {
                                    Some(index) => index,
                                    None => {
                                        self.errors.add_with_context(
                                            format!(
                                                "The type '{}' does not have a field named '{}'",
                                                name.0, field.name.0
                                            ),
                                            field.name.1,
                                            "Type defined here:",
                                            type_span,
                                        );
                                        usize::MAX
                                    }
                                }
                            });
                            type_id
                        }
                        TypeDef::Enum(_) => {
                            self.errors.add_with_context(
                                format!(
                                    "Tried to create a value of type '{}' as a struct, but it is an enum.",
                                    name.0,
                                ),
                                name.1,
                                "Type defined here:",
                                type_span,
                            );
                            TypeId::UNKNOWN
                        }
                    },
                    None => {
                        // TODO: add similar type/generic/function names as contexts
                        self.errors
                            .add(format!("Unknown type '{}'", name.0), name.1);
                        TypeId::UNKNOWN
                    }
                };
                Expr::StructLiteral(StructLiteral {
                    type_id,
                    name: *name,
                    fields,
                })
            }
            ast::Expr::VariantLiteral(ast::VariantLiteral {
                enum_name,
                name,
                payload,
            }) => {
                let (type_id, variant_index) = match self.type_map.get(&enum_name.0) {
                    Some(&(type_id, type_span, _)) => match &self.types[type_id.get()] {
                        TypeDef::Enum(r#enum) => {
                            let variant_index = match r#enum
                                .variants
                                .iter()
                                .position(|variant| variant.name.0 == name.0)
                            {
                                Some(index) => index,
                                None => {
                                    self.errors.add_with_context(
                                        format!(
                                            "The type '{}' does not have a variant named '{}'",
                                            enum_name.0, name.0
                                        ),
                                        name.1,
                                        "Type defined here:",
                                        type_span,
                                    );
                                    usize::MAX
                                }
                            };
                            (type_id, variant_index)
                        }
                        TypeDef::Struct(_) => {
                            self.errors.add_with_context(
                                format!(
                                    "Tried to create a value of type '{}' as an enum, but it is a struct.",
                                    name.0,
                                ),
                                name.1,
                                "Type defined here:",
                                type_span,
                            );
                            (TypeId::UNKNOWN, usize::MAX)
                        }
                    },
                    None => {
                        // TODO: add similar type/function/generic names as contexts
                        self.errors
                            .add(format!("Unknown type '{}'", enum_name.0), enum_name.1);
                        (TypeId::UNKNOWN, usize::MAX)
                    }
                };
                let payload = payload
                    .as_ref()
                    .map(|payload| Box::new(self.map_expr(payload)));
                Expr::VariantLiteral(VariantLiteral {
                    type_id,
                    variant_index,
                    enum_name: *enum_name,
                    name: *name,
                    payload,
                })
            }
            ast::Expr::Index(ast::Index { expr, index }) => Expr::Index(Index {
                expr: Box::new(self.map_expr(expr)),
                index: Box::new(self.map_expr(index)),
            }),
            ast::Expr::Member(ast::Member { expr, member }) => Expr::Member(Member {
                expr: Box::new(self.map_expr(expr)),
                // Can't link the member to the actual struct field
                // because we do not yet know which type/struct expr is.
                member: *member,
                // Default values
                type_id: TypeId::UNKNOWN,
                field_index: usize::MAX,
            }),
            ast::Expr::Var(name) => {
                match self.scopes.iter().rev().find_map(|scope| scope.get(name)) {
                    Some((id, _)) => Expr::Var(*id),
                    None if let Some((id, _)) = self.global_map.get(name) => {
                        self.cycle_checker.link_to(DefId::Global(*id));
                        Expr::Global(GlobalId(id.get()))
                    }
                    None => {
                        // TODO: add context if variable is defined in a different namespace (e.g. as a type or function)
                        // TODO: add context if variable is a non-const var in the global scope
                        // TODO: add similarly named variables as context
                        self.errors
                            .add(format!("Unknown variable '{}'", name), *span);
                        Expr::Var(VarId::UNKNOWN)
                    }
                }
            }
            ast::Expr::Int(symbol) => {
                Expr::Int(symbol.with(|int_str| self.parse_int((int_str, *span))))
            }
            ast::Expr::Bool(bool) => Expr::Bool(*bool),
            ast::Expr::Char(char) => Expr::Char(*char),
            ast::Expr::String(string) => Expr::String(*string),
            ast::Expr::Range(ast::Range { start, end }) => Expr::Range(Range {
                start: Box::new(self.map_expr(start)),
                end: Box::new(self.map_expr(end)),
            }),
            ast::Expr::FormatString(ast::FormatString { segments, end_text }) => {
                Expr::FormatString(FormatString {
                    segments: segments
                        .iter()
                        .map(|(text, expr)| (*text, self.map_expr(expr)))
                        .collect(),
                    end_text: *end_text,
                })
            }
        };
        (expr, *span)
    }

    #[must_use]
    fn map_type(&mut self, (r#type, span): &'ast ast::SpannedType) -> Spanned<Type> {
        let ast::Type { name, generics } = r#type;
        if (name.0 == SymbolId::INT
            || name.0 == SymbolId::BOOL
            || name.0 == SymbolId::CHAR
            || name.0 == SymbolId::STRING)
            && !generics.is_empty()
        {
            self.errors
                .add(format!("'{}' takes no generic arguments", name.0), *span);
        }
        if name.0 == SymbolId::LIST && generics.len() != 1 {
            self.errors
                .add(format!("'list<Element>' takes one generic argument"), *span);
        }
        if name.0 == SymbolId::MAP && generics.len() != 2 {
            self.errors.add(
                format!("'map<Key, Value>' takes two generic arguments"),
                *span,
            );
        }
        let mut generics = generics
            .iter()
            .map(|generic| self.map_type(generic).0)
            .collect::<Vec<_>>();
        let num_generics = generics.len();
        let r#type = match name.0 {
            s if s == SymbolId::INT => Type::Int,
            s if s == SymbolId::BOOL => Type::Bool,
            s if s == SymbolId::CHAR => Type::Char,
            s if s == SymbolId::STRING => Type::string(),
            s if s == SymbolId::LIST => {
                let element = generics.into_iter().next().unwrap_or(Type::UNKNOWN);
                if num_generics != 1 {
                    self.errors.add(
                        format!(
                            "'list' takes a generic type, but {} were provided. Example: list<int>",
                            num_generics
                        ),
                        *span,
                    );
                }
                Type::List(Box::new(element))
            }
            s if s == SymbolId::MAP => {
                let mut iter = generics.into_iter();
                let key = iter.next().unwrap_or(Type::UNKNOWN);
                let value = iter.next().unwrap_or(Type::UNKNOWN);
                if num_generics != 2 {
                    self.errors.add(
                        format!(
                            "'map' takes two generic types, but {} were provided. Example: map<string, int>",
                            num_generics
                        ),
                        *span,
                    );
                }
                Type::Map {
                    key: Box::new(key),
                    value: Box::new(value),
                }
            }
            _ if let Some(generic_index) =
                self.generics.iter().position(|generic| generic.0 == name.0) =>
            {
                self.used_generics[generic_index] = true;
                if num_generics != 0 {
                    self.errors
                        .add("A generic parameter cannot take generic arguments", *span);
                }
                Type::Generic(GenericId(generic_index))
            }
            _ => {
                let id = match self.type_map.get(&name.0) {
                    Some(&(type_id, _, num_generics)) => {
                        if generics.len() < num_generics {
                            // Span on only the closing '>' of the generic arguments.
                            let span = Span {
                                start: span.end - 1,
                                ..*span
                            };
                            self.errors.add(
                                format!(
                                    "The type '{}' requires {} generic arguments, but only {} are given",
                                    name.0,
                                    num_generics,
                                    generics.len(),
                                ),
                                span,
                            );
                            generics.extend(std::iter::repeat_n(
                                Type::UNKNOWN,
                                num_generics - generics.len(),
                            ));
                        }
                        if generics.len() > num_generics {
                            // TODO: narrower span on only the first extra generic argument
                            self.errors.add(
                                format!(
                                    "The type '{}' only takes {} generic arguments, but found {}",
                                    name.0,
                                    num_generics,
                                    generics.len()
                                ),
                                *span,
                            );
                            generics.truncate(num_generics);
                        }
                        type_id
                    }
                    None => {
                        // TODO: add similarly named types/functions/generics as contexts
                        self.errors
                            .add(format!("Unknown type '{}'", name.0), name.1);
                        TypeId::UNKNOWN
                    }
                };
                Type::Named { id, generics }
            }
        };
        (r#type, *span)
    }

    #[must_use]
    fn add_local(&mut self, name: Name) -> (VarId, Option<VarId>) {
        let id = VarId(self.local_spans.len());
        self.local_spans.push(name.1);
        let prev = self.scopes.last_mut().unwrap().insert(name.0, (id, name.1));
        (id, prev.map(|(id, _)| id))
    }

    #[must_use]
    fn parse_int(&mut self, (input, span): Spanned<&str>) -> Int {
        let err = match input.parse() {
            Ok(int) => return int,
            Err(err) => err,
        };
        let message = match err.kind() {
            IntErrorKind::Empty => unreachable!("Empty integers should be impossible."),
            IntErrorKind::Zero => unreachable!("Zeroes should be allowed."),
            IntErrorKind::InvalidDigit => format!(
                "not a decimal digit: '{}'",
                input.chars().find(|c| !c.is_digit(10)).unwrap()
            ),
            IntErrorKind::PosOverflow => {
                format!("integer value may not be greater than {}", Int::MAX)
            }
            IntErrorKind::NegOverflow => {
                format!("integer value may not be smaller than {}", Int::MIN)
            }
            _ => unimplemented!(),
        };
        self.errors.add(message, span);
        0 // Default value
    }

    /// Returns the first non-matched symbol in `suffix_segments` on error.
    #[must_use]
    fn find_module(
        &self,
        current_path: &str,
        suffix_segments: &[Spanned<SymbolId>],
    ) -> Result<&Module<'ast>, Spanned<SymbolId>> {
        debug_assert!(!suffix_segments.is_empty(), "Path should not be empty");

        SymbolId::with_iter(
            suffix_segments.iter().map(|(symbol_id, _)| *symbol_id),
            |relative_segments| {
                let absolute_segments =
                    crate::module_path_segments(current_path).chain(relative_segments.clone());
                let (module, num_eq) = self
                    .modules
                    .iter()
                    .map(|module| {
                        let num_eq = match module.is_dependency {
                            true => crate::module_path_segments(&module.path)
                                .zip(relative_segments.clone())
                                .take_while(|(l, r)| l == r)
                                .count(),
                            false => crate::module_path_segments(&module.path)
                                .zip(absolute_segments.clone())
                                .take_while(|(l, r)| l == r)
                                .count(),
                        };
                        (module, num_eq)
                    })
                    .max_by_key(|(_, num_eq)| *num_eq)
                    .unwrap();
                let num_suffix_eq = num_eq - crate::module_path_segments(current_path).count();
                if num_suffix_eq < suffix_segments.len() {
                    return Err(suffix_segments[num_suffix_eq]);
                }
                Ok(module)
            },
        )
    }
}

fn reorder_globals(funcs: &mut Vec<Func>, globals: &mut Vec<Global>, ordering: &[GlobalId]) {
    // NOTE: Cycle detection only needs to apply to the current package, not dependencies.
    // The current implementation does apply it to dependencies (even though it does nothing),
    // which is why it needs to reorder everything.

    debug_assert_eq!(globals.len(), ordering.len());
    let mut mapping = (0..ordering.len()).map(GlobalId).collect::<Vec<_>>();
    mapping.sort_unstable_by_key(|id| ordering[id.get()]);
    debug_assert!(
        (0..ordering.len()).all(|i| ordering[mapping[i].get()] == GlobalId(i)),
        "Global ordering does not contain all elements"
    );
    let reorder_expr = |expr: &mut Spanned<Expr>| {
        on_expr(expr, &|(expr, _): &mut Spanned<Expr>| match expr {
            Expr::Global(id) => *id = mapping[id.get()],
            _ => {}
        })
    };
    for global in &mut *globals {
        global.id = mapping[global.id.get()];
        match &mut global.value {
            GlobalValue::Normal(value) => reorder_expr(value),
            GlobalValue::Compiled => {}
        }
    }
    for func in funcs {
        match &mut func.body {
            FuncBody::Normal(stmts) => {
                for stmt in stmts {
                    on_stmt(stmt, &|_| {}, &reorder_expr);
                }
            }
            FuncBody::Compiled(_func) => {
                #[cfg(debug_assertions)]
                for block in &mut _func.blocks {
                    for stmt in &mut block.stmts {
                        match &mut stmt.op {
                            // NOTE: MIR should probably use the same GlobalId type as HIR,
                            // but make sure to initialize globals first in the interpreter
                            mir::Op::AssignToGlobal {
                                target: id,
                                value: _,
                            }
                            | mir::Op::Global(id) => {
                                assert_eq!(
                                    *id,
                                    mapping[id.get()],
                                    "Global reordering should not affect compiled dependencies"
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    // Reorder globals according to the updated IDs
    globals.sort_by_key(|global| global.id);
}

fn on_stmt(stmt: &mut Stmt, f_stmt: &impl Fn(&mut Stmt), f_expr: &impl Fn(&mut Spanned<Expr>)) {
    let on_stmts = |stmts: &mut [Stmt]| {
        stmts
            .iter_mut()
            .for_each(|stmt| on_stmt(stmt, f_stmt, f_expr))
    };
    f_stmt(stmt);
    match stmt {
        Stmt::VarDef(var_def) => f_expr(&mut var_def.value),
        Stmt::Expr(expr) => f_expr(expr),
        Stmt::Assign(assign) => {
            f_expr(&mut assign.target);
            f_expr(&mut assign.value);
        }
        Stmt::If(r#if) => {
            r#if.choices.iter_mut().for_each(|choice| {
                f_expr(&mut choice.cond);
                on_stmts(&mut choice.then);
            });
            if let Some(r#else) = &mut r#if.r#else {
                on_stmts(r#else);
            }
        }
        Stmt::Match(r#match) => {
            f_expr(&mut r#match.expr);
            r#match
                .arms
                .iter_mut()
                .for_each(|arm| on_stmts(&mut arm.body));
        }
        Stmt::For(r#for) => {
            f_expr(&mut r#for.iter);
            on_stmts(&mut r#for.body);
        }
        Stmt::While(r#while) => {
            f_expr(&mut r#while.cond);
            on_stmts(&mut r#while.body);
        }
        Stmt::Loop(r#loop) => on_stmts(&mut r#loop.body),
        Stmt::Break(_) | Stmt::Continue(_) | Stmt::Return(_) => {}
    }
}

fn on_expr(expr: &mut Spanned<Expr>, f: &impl Fn(&mut Spanned<Expr>)) {
    macro_rules! on_expr {
        ($($expr:expr),*$(,)?) => {{
            $(on_expr(&mut $expr, f));*
        }};
        (each $list:expr) => {
            $list.iter_mut().for_each(|expr| on_expr(expr, f))
        };
    }
    f(expr);
    use Expr::*;
    match &mut expr.0 {
        Binary(binary) => {
            on_expr!(binary.left, binary.right);
        }
        Unary(unary) => on_expr!(unary.expr),
        Call(call) => on_expr!(each call.args),
        List(list) => on_expr!(each list.elements),
        Map(map) => map
            .pairs
            .iter_mut()
            .for_each(|pair| on_expr!(pair.key, pair.value)),
        StructLiteral(struct_literal) => struct_literal
            .fields
            .iter_mut()
            .for_each(|field| on_expr!(&mut field.value)),
        VariantLiteral(variant_literal) => {
            if let Some(payload) = &mut variant_literal.payload {
                on_expr!(*payload)
            }
        }
        Index(index) => on_expr!(index.expr, index.index),
        Member(member) => on_expr!(member.expr),
        Range(range) => on_expr!(range.start, range.end),
        FormatString(format_string) => format_string
            .segments
            .iter_mut()
            .for_each(|(_, expr)| on_expr!(*expr)),
        Int(_) | Bool(_) | Char(_) | String(_) | Var(_) | Global(_) | EmptyList(_)
        | EmptyMap(_) => {}
        VarRef(_) | Deref(_) | Copy(_) => unreachable!(),
    }
}
