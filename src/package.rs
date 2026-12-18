use crate::{Context, Mir, Source, SourceId, Spanned, Symbols, TypedHir, hir, mir, typed_hir};

pub use crate::hir::{FuncId, GlobalId, TypeId};

pub struct Package {
    pub ctx: Context,
    pub name: String,
    pub mir: Mir,
    pub func_signatures: Vec<FuncSignature>,
    pub types: Vec<typed_hir::TypeDef>,
    pub globals: Vec<typed_hir::Global>,
    pub modules: Vec<Module>,
}

impl Package {
    // Technically it does not matter whether this takes TypedHir or Hir,
    // but since the Hir is consumed when creating TypedHir,
    // taking TypedHir here is more convenient in a normal compilation pipeline.
    pub fn new(ctx: &Context, name: String, mir: Mir, typed_hir: &TypedHir) -> Self {
        let sources = ctx.sources.clone();
        let mut symbols = Symbols::new();
        let mut modules = sources
            .iter()
            .map(|(source_id, _)| Module {
                source_id,
                func_map: hir::FuncMap::new(),
                type_map: hir::TypeMap::new(),
                global_map: hir::GlobalMap::new(),
            })
            .collect::<Vec<_>>();

        for func in &typed_hir.funcs {
            debug_assert_ne!(func.source_id, SourceId::DEFAULT);
            modules[func.source_id.get()]
                .func_map
                .insert(func.name.0, (func.id, func.name.1));
        }
        for r#type in &typed_hir.types {
            debug_assert_ne!(r#type.source_id(), SourceId::DEFAULT);
            modules[r#type.source_id().get()]
                .type_map
                .insert(r#type.name().0, (r#type.id(), r#type.name().1));
        }
        for global in &typed_hir.globals {
            debug_assert_ne!(global.source_id, SourceId::DEFAULT);
            modules[global.source_id.get()]
                .global_map
                .insert(global.name.0, (global.id, global.name.1));
        }
        ctx.with(|| {
            // MIR has *at least* 1 more function, since Typed-HIR doesn't have %start functions.
            debug_assert!(mir.funcs.len() > typed_hir.funcs.len());

            let mut map_name = |name: &typed_hir::Name| {
                let (symbol_id, span) = *name;
                let symbol_id = symbol_id.with(|str| symbols.get_or_add(str));
                (symbol_id, span)
            };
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
                            // source_id stays the same, since the sources were cloned.
                            source_id: *source_id,
                            // Names need to change, since only some symbols are retained.
                            name: map_name(name),
                            generics: generics.iter().map(&mut map_name).collect(),
                            params: params
                                .iter()
                                .map(|param| hir::Param {
                                    // var_id is not used by append_to_hir, so its value doesn't really matter.
                                    var_id: param.var_id,
                                    name: map_name(&param.name),
                                    r#type: param.r#type.clone(),
                                })
                                .collect(),
                            // Types also stay the same.
                            return_type: return_type.clone(),
                            num_locals: *num_locals,
                        }
                    },
                )
                .collect();
            let types = typed_hir
                .types
                .iter()
                .map(|r#type| match r#type {
                    typed_hir::TypeDef::Struct(typed_hir::Struct {
                        id,
                        source_id,
                        name,
                        generics,
                        fields,
                    }) => typed_hir::TypeDef::Struct(typed_hir::Struct {
                        id: *id,
                        source_id: *source_id,
                        name: map_name(name),
                        generics: generics.iter().map(&mut map_name).collect(),
                        fields: fields
                            .iter()
                            .map(|typed_hir::Field { name, r#type }| typed_hir::Field {
                                name: map_name(name),
                                r#type: r#type.clone(),
                            })
                            .collect(),
                    }),
                    typed_hir::TypeDef::Enum(typed_hir::Enum {
                        id,
                        source_id,
                        name,
                        generics,
                        variants,
                    }) => typed_hir::TypeDef::Enum(typed_hir::Enum {
                        id: *id,
                        source_id: *source_id,
                        name: map_name(name),
                        generics: generics.iter().map(&mut map_name).collect(),
                        variants: variants
                            .iter()
                            .map(|typed_hir::Variant { name, payload }| typed_hir::Variant {
                                name: map_name(name),
                                payload: payload.clone(),
                            })
                            .collect(),
                    }),
                })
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
                        source_id: *source_id,
                        name: map_name(name),
                        value: hir::GlobalValue::Compiled,
                        r#type: r#type.clone(),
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
        })
    }

    pub fn append_to_hir(
        &self,
        ctx: &mut Context,
        modules: &mut Vec<hir::Module>,
        funcs: &mut Vec<hir::Func>,
        types: &mut Vec<hir::TypeDef>,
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
            .map(|(_, source)| {
                // FIXME: this can coincide with an existing submodule's path
                //        maybe differentiating between sources should be done with absolute paths?
                //        alternatively, packages could use a special prefix like '/',
                //        although that does not resolve conflicts between packages with the same name
                let path = format!("{}/{}", self.name, source.path);
                match ctx.sources.find(&path) {
                    Some(source_id) => source_id,
                    None => ctx.sources.add(Source {
                        path,
                        text: source.text.clone(),
                    }),
                }
            })
            .collect::<Vec<_>>();
        let map_source = |id: SourceId| {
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
                modules.push(hir::Module::new_dependency(
                    map_source(*source_id),
                    func_map
                        .iter()
                        .map(|(symbol_id, (func_id, span))| {
                            // Since functions are appended, the FuncId needs to increase appropriately.
                            let value = (FuncId(funcs.len() + func_id.get()), *span);
                            (*symbol_id, value)
                        })
                        .collect(),
                    type_map
                        .iter()
                        .map(|(symbol_id, (type_id, span))| {
                            let value = (TypeId(types.len() + type_id.get()), *span);
                            (*symbol_id, value)
                        })
                        .collect(),
                    global_map
                        .iter()
                        .map(|(symbol_id, (global_id, span))| {
                            let value = (GlobalId(globals.len() + global_id.get()), *span);
                            (*symbol_id, value)
                        })
                        .collect(),
                ));
            }
        });
        let map_name = |name: &typed_hir::Name| {
            let (symbol_id, mut span) = *name;
            let symbol_id = symbol_map[symbol_id.get()];
            span.source_id = map_source(span.source_id);
            (symbol_id, span)
        };
        fn map_type(r#type: &mut hir::Type, offset: usize) {
            match r#type {
                hir::Type::Ref(r#type) => map_type(r#type, offset),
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
            let (mut r#type, mut span) = r#type.clone();
            map_type(&mut r#type, type_id_offset);
            span.source_id = map_source(span.source_id);
            (r#type, span)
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
                source_id: map_source(*source_id),
                name: map_name(name),
                generics: generics.iter().map(map_name).collect(),
                params: params
                    .iter()
                    .map(
                        |typed_hir::Param {
                             var_id,
                             name,
                             r#type,
                         }| hir::Param {
                            var_id: *var_id,
                            name: map_name(name),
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
            types.push(match type_def {
                typed_hir::TypeDef::Struct(typed_hir::Struct {
                    id: _,
                    source_id,
                    name,
                    generics,
                    fields,
                }) => hir::TypeDef::Struct(hir::Struct {
                    id: TypeId(types.len()),
                    source_id: map_source(*source_id),
                    name: map_name(name),
                    generics: generics.iter().map(map_name).collect(),
                    fields: fields
                        .iter()
                        .map(|typed_hir::Field { name, r#type }| hir::Field {
                            name: map_name(name),
                            r#type: map_spanned_type(r#type),
                        })
                        .collect(),
                }),
                typed_hir::TypeDef::Enum(typed_hir::Enum {
                    id: _,
                    source_id,
                    name,
                    generics,
                    variants,
                }) => hir::TypeDef::Enum(hir::Enum {
                    id: TypeId(types.len()),
                    source_id: map_source(*source_id),
                    name: map_name(name),
                    generics: generics.iter().map(map_name).collect(),
                    variants: variants
                        .iter()
                        .map(|typed_hir::Variant { name, payload }| hir::Variant {
                            name: map_name(name),
                            payload: payload.as_ref().map(map_spanned_type),
                        })
                        .collect(),
                }),
            });
        }
        for global in &self.globals {
            let mut r#type = global.r#type.clone();
            map_type(&mut r#type, type_id_offset);
            globals.push(hir::Global {
                id: hir::GlobalId(globals.len()),
                source_id: map_source(global.source_id),
                name: map_name(&global.name),
                value: hir::GlobalValue::Compiled,
                r#type,
            });
        }
        if self.globals.len() > 0 {
            todo!("make sure %init and %main of the package get called")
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
