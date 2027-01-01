use error::Span;

use crate::{Context, Mir, SourceId, Sources, Spanned, Symbols, TypedHir, hir, mir, typed_hir};

pub use crate::hir::{FuncId, GlobalId, TypeId};

pub struct Package {
    pub ctx: Context,
    pub name: String,
    pub mir: Mir,
    pub func_signatures: Vec<FuncSignature>,
    pub types: Vec<typed_hir::EnumStruct>,
    pub globals: Vec<typed_hir::Global>,
    pub modules: Vec<Module>,
}

impl Package {
    // Technically it does not matter whether this takes TypedHir or Hir,
    // but since the Hir is consumed when creating TypedHir,
    // taking TypedHir here is more convenient in a normal compilation pipeline.
    pub fn new(ctx: &Context, name: String, mir: Mir, typed_hir: &TypedHir) -> Self {
        // MIR has *at least* 1 more function, since Typed-HIR doesn't have %start functions.
        debug_assert!(mir.funcs.len() > typed_hir.funcs.len());

        let mut sources = Sources::new();
        let mut symbols = Symbols::new();
        let mut modules = Vec::<Module>::new();
        let mut source_map = vec![None; ctx.sources.len()];

        // Using macros to get around borrowing rules here.
        macro_rules! map_source_id {
            ($source_id:expr) => {{
                let source_id = $source_id; // Prevent duplicating side-effects
                source_map[source_id.get()].unwrap_or_else(|| {
                    let new_source_id = sources.add(ctx.sources[source_id].clone());
                    modules.push(Module {
                        source_id: new_source_id,
                        func_map: hir::FuncMap::new(),
                        type_map: hir::TypeMap::new(),
                        global_map: hir::GlobalMap::new(),
                    });
                    source_map[source_id.get()] = Some(new_source_id);
                    new_source_id
                })
            }};
        }
        macro_rules! map_span {
            ($span:expr) => {{
                let mut span = $span;
                span.source_id = map_source_id!(span.source_id);
                span
            }};
        }
        macro_rules! map_name {
            ($name:expr) => {{
                let (symbol_id, span) = $name;
                let symbol_id = symbols.get_or_add(&ctx.symbols[symbol_id]);
                (symbol_id, map_span!(span))
            }};
        }
        macro_rules! map_spanned_type {
            ($type:expr) => {{
                let (r#type, span) = $type;
                (r#type.clone(), map_span!(*span))
            }};
        }
        macro_rules! map_list {
            ($list:expr, $module_map:ident, $to_value:expr) => {
                for element in $list {
                    debug_assert_ne!(element.source_id, SourceId::DEFAULT);
                    let name = map_name!(element.name);
                    let source_id = map_source_id!(element.source_id);
                    modules[source_id.get()]
                        .$module_map
                        .insert(name.0, $to_value(element, name));
                }
            };
        }
        map_list!(
            &typed_hir.funcs,
            func_map,
            |func: &hir::Func, name: hir::Name| (func.id, name.1, func.params.len())
        );
        map_list!(
            &typed_hir.types,
            type_map,
            |r#type: &hir::EnumStruct, name: hir::Name| (r#type.id, name.1, r#type.generics.len())
        );
        map_list!(
            &typed_hir.globals,
            global_map,
            |global: &hir::Global, name: hir::Name| (global.id, name.1)
        );
        let func_signatures = typed_hir
            .funcs
            .iter()
            .map(
                |typed_hir::Func {
                     source_id,
                     name,
                     generics,
                     params,
                     return_type,
                     num_locals,
                     ..
                 }| {
                    FuncSignature {
                        source_id: map_source_id!(*source_id),
                        // Names need to change, since only some symbols are retained.
                        name: map_name!(*name),
                        generics: generics.iter().map(|name| map_name!(*name)).collect(),
                        params: params
                            .iter()
                            .map(|param| hir::Param {
                                // var_id is not used by append_to_hir, so its value doesn't really matter.
                                var_id: param.var_id,
                                name: map_name!(param.name),
                                is_ref: param.is_ref,
                                r#type: map_spanned_type!(&param.r#type),
                            })
                            .collect(),
                        return_type: return_type.as_ref().map(|r#type| map_spanned_type!(r#type)),
                        num_locals: *num_locals,
                    }
                },
            )
            .collect();
        let types = typed_hir
            .types
            .iter()
            .map(
                |typed_hir::EnumStruct {
                     on_drop,
                     copy_func,
                     id,
                     source_id,
                     name,
                     generics,
                     variants,
                     fields,
                 }| {
                    hir::EnumStruct {
                        on_drop: *on_drop,
                        copy_func: *copy_func,
                        id: *id,
                        source_id: map_source_id!(*source_id),
                        name: map_name!(*name),
                        generics: generics.iter().map(|name| map_name!(*name)).collect(),
                        fields: fields
                            .iter()
                            .map(|typed_hir::Field { name, r#type }| typed_hir::Field {
                                name: map_name!(*name),
                                r#type: map_spanned_type!(r#type),
                            })
                            .collect(),
                        variants: variants
                            .iter()
                            .map(|typed_hir::Variant { name, payload }| typed_hir::Variant {
                                name: map_name!(*name),
                                payload: payload.as_ref().map(|r#type| map_spanned_type!(r#type)),
                            })
                            .collect(),
                    }
                },
            )
            .collect();
        let globals = typed_hir
            .globals
            .iter()
            .map(
                |typed_hir::Global {
                     id,
                     source_id,
                     name,
                     value: _,
                     r#type,
                 }| hir::Global {
                    id: *id,
                    source_id: map_source_id!(*source_id),
                    name: map_name!(*name),
                    value: hir::GlobalValue::Compiled,
                    r#type: r#type.clone(), // Not spanned, so can be cloned normally.
                },
            )
            .collect();
        Self {
            ctx: Context { sources, symbols },
            name,
            mir,
            func_signatures,
            types,
            globals,
            modules,
        }
    }

    pub fn append_to_hir(
        &self,
        ctx: &mut Context,
        modules: &mut Vec<hir::Module>,
        funcs: &mut Vec<hir::Func>,
        types: &mut Vec<hir::EnumStruct>,
        globals: &mut Vec<hir::Global>,
        dependencies_start_funcs: &mut Vec<mir::Func>,
    ) {
        let symbol_map = self
            .ctx
            .symbols
            .iter()
            .map(|(_, symbol_str)| ctx.symbols.get_or_add(symbol_str))
            .collect::<Vec<_>>();
        let source_map = self
            .ctx
            .sources
            .iter()
            .map(|(_, source)| match ctx.sources.find(&source.module_path) {
                Some(source_id) => {
                    debug_assert!(ctx.with(|| {
                        source_id.with(|existing_source| existing_source.text == source.text)
                    }));
                    source_id
                }
                None => ctx.sources.add(source.clone()),
            })
            .collect::<Vec<_>>();
        let map_source_id = |id: SourceId| {
            debug_assert_ne!(id, SourceId::DEFAULT);
            source_map[id.get()]
        };
        ctx.with(|| {
            for Module {
                source_id,
                func_map,
                type_map,
                global_map,
            } in &self.modules
            {
                macro_rules! map_list {
                    ($module_map:ident, $map_value:expr) => {
                        $module_map
                            .iter()
                            .map(|(&symbol_id, &value)| {
                                // Since functions are appended, the FuncId needs to increase appropriately.
                                let value = $map_value(value);
                                (symbol_map[symbol_id.get()], value)
                            })
                            .collect()
                    }
                }

                modules.push(hir::Module::new_dependency(
                    map_source_id(*source_id),
                    // Since functions are appended, the FuncId needs to increase appropriately.
                    map_list!(func_map, |(func_id, span, num_params): (FuncId, _, _)| {
                        (FuncId(funcs.len() + func_id.get()), span, num_params)
                    }),
                    map_list!(type_map, |(type_id, span, num_generics): (TypeId, _, _)| {
                        (TypeId(types.len() + type_id.get()), span, num_generics)
                    }),
                    map_list!(global_map, |(global_id, span): (GlobalId, _)| {
                        (GlobalId(globals.len() + global_id.get()), span)
                    }),
                ));
            }
        });
        let map_span = |span: Span| Span {
            source_id: map_source_id(span.source_id),
            ..span
        };
        let map_name = |name: &typed_hir::Name| (symbol_map[name.0.get()], map_span(name.1));
        fn map_type(r#type: &mut hir::Type, offset: usize) {
            match r#type {
                hir::Type::List(element) => map_type(element, offset),
                hir::Type::Map { key, value } => {
                    map_type(key, offset);
                    map_type(value, offset);
                }
                hir::Type::Named { id, generics } => {
                    id.0 += offset;
                    for generic in generics {
                        map_type(generic, offset);
                    }
                }
                _ => {}
            }
        }
        let type_id_offset = types.len();
        let func_id_offset = funcs.len();
        let global_id_offset = globals.len();
        let map_spanned_type = |r#type: &Spanned<typed_hir::Type>| {
            let (mut r#type, span) = r#type.clone();
            map_type(&mut r#type, type_id_offset);
            (r#type, map_span(span))
        };
        let map_mir_func = |mir_func: &mir::Func| mir::Func {
            name: mir_func.name.clone(),
            stack_space: mir_func.stack_space,
            blocks: mir_func
                .blocks
                .iter()
                .map(|block| mir::Block {
                    stmts: block
                        .stmts
                        .iter()
                        .map(|stmt| {
                            let mut stmt = stmt.clone();
                            match &mut stmt.op {
                                mir::Op::Call { func_id, .. } => {
                                    *func_id = FuncId(func_id_offset + func_id.get());
                                }
                                mir::Op::AssignToGlobal { target: id, .. }
                                | mir::Op::Global(id) => {
                                    *id = GlobalId(global_id_offset + id.get());
                                }
                                _ => {}
                            }
                            stmt
                        })
                        .collect(),
                    branch: block.branch.clone(),
                })
                .collect(),
        };
        for (
            FuncSignature {
                source_id,
                name,
                generics,
                params,
                return_type,
                num_locals,
            },
            mir_func,
        ) in std::iter::zip(&self.func_signatures, &self.mir.funcs)
        {
            funcs.push(hir::Func {
                id: FuncId(funcs.len()),
                source_id: map_source_id(*source_id),
                name: map_name(name),
                generics: generics.iter().map(map_name).collect(),
                params: params
                    .iter()
                    .map(
                        |typed_hir::Param {
                             var_id,
                             name,
                             is_ref,
                             r#type,
                         }| hir::Param {
                            var_id: *var_id,
                            name: map_name(name),
                            is_ref: *is_ref,
                            r#type: map_spanned_type(r#type),
                        },
                    )
                    .collect(),
                return_type: return_type.as_ref().map(map_spanned_type),
                body: hir::FuncBody::Compiled(map_mir_func(mir_func)),
                num_locals: *num_locals,
            });
        }
        {
            debug_assert_eq!(self.func_signatures.len() + 1, self.mir.funcs.len());
            // Only the %start function has no Typed-HIR equivalent.
            dependencies_start_funcs.push(map_mir_func(self.mir.funcs.last().unwrap()));
        }
        for type_def in &self.types {
            let typed_hir::EnumStruct {
                on_drop,
                copy_func,
                id: _,
                source_id,
                name,
                generics,
                variants,
                fields,
            } = type_def;
            let map_spanned_func_id = |(func_id, span): Spanned<FuncId>| {
                let id = FuncId(func_id_offset + func_id.get());
                (id, map_span(span))
            };
            types.push(hir::EnumStruct {
                on_drop: on_drop.map(map_spanned_func_id),
                copy_func: copy_func.map(map_spanned_func_id),
                id: TypeId(types.len()),
                source_id: map_source_id(*source_id),
                name: map_name(name),
                generics: generics.iter().map(map_name).collect(),
                fields: fields
                    .iter()
                    .map(|typed_hir::Field { name, r#type }| hir::Field {
                        name: map_name(name),
                        r#type: map_spanned_type(r#type),
                    })
                    .collect(),
                variants: variants
                    .iter()
                    .map(|typed_hir::Variant { name, payload }| hir::Variant {
                        name: map_name(name),
                        payload: payload.as_ref().map(map_spanned_type),
                    })
                    .collect(),
            });
        }
        for global in &self.globals {
            let mut r#type = global.r#type.clone();
            map_type(&mut r#type, type_id_offset);
            globals.push(hir::Global {
                id: hir::GlobalId(globals.len()),
                source_id: map_source_id(global.source_id),
                name: map_name(&global.name),
                value: hir::GlobalValue::Compiled,
                r#type,
            });
        }
    }
}

pub struct FuncSignature {
    pub source_id: SourceId,
    pub name: typed_hir::Name,
    pub generics: Vec<typed_hir::Name>,
    pub params: Vec<typed_hir::Param>,
    pub return_type: Option<Spanned<typed_hir::Type>>,
    pub num_locals: usize,
}

pub struct Module {
    pub source_id: SourceId,
    pub func_map: hir::FuncMap,
    pub type_map: hir::TypeMap,
    pub global_map: hir::GlobalMap,
}
