use crate::{Context, Mir, SourceId, Spanned, Symbols, TypedHir, hir, typed_hir};

// FIXME: this does not take into account module structure

pub struct Package {
    pub ctx: Context,
    pub name: String,
    pub mir: Mir,
    pub func_signatures: Vec<FuncSignature>,
    pub types: Vec<typed_hir::TypeDef>,
}

impl Package {
    // Technically it does not matter whether this takes TypedHir or Hir,
    // but since the Hir is consumed when creating TypedHir,
    // taking TypedHir here is more convenient in a normal compilation pipeline.
    pub fn new(ctx: &Context, name: String, mir: Mir, typed_hir: &TypedHir) -> Self {
        // TODO: clone ctx, keeping only the symbols that are actually used

        let sources = ctx.sources.clone();
        let mut symbols = Symbols::new();

        ctx.with(|| {
            debug_assert_eq!(mir.funcs.len(), typed_hir.funcs.len());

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
                        }
                    },
                )
                .collect();
            Self {
                ctx: Context { sources, symbols },
                name,
                mir,
                func_signatures,
                types: typed_hir.types.clone(),
            }
        })
    }

    pub fn append_to_hir(
        &self,
        ctx: &mut Context,
        vars: &mut Vec<hir::Name>,
        funcs: &mut Vec<hir::Func>,
        types: &mut Vec<hir::TypeDef>,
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
            .map(|(_, source)| match ctx.sources.find(&source.path) {
                Some(source_id) => source_id,
                None => ctx.sources.add(source.clone()),
            })
            .collect::<Vec<_>>();

        let mut add_var = |name| {
            let id = hir::VarId(vars.len());
            vars.push(name);
            id
        };
        let map_source = |id: SourceId| match id == SourceId::DEFAULT {
            true => SourceId::DEFAULT,
            false => source_map[id.get()],
        };
        let map_name = |name: &typed_hir::Name| {
            let (symbol_id, mut span) = *name;
            let symbol_id = symbol_map[symbol_id.get()];
            span.source = map_source(span.source);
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
        let map_type = |r#type: &Spanned<typed_hir::Type>| {
            let (mut r#type, mut span) = r#type.clone();
            map_type(&mut r#type, type_id_offset);
            span.source = map_source(span.source);
            (r#type, span)
        };
        for (
            FuncSignature {
                source_id,
                name,
                generics,
                params,
                return_type,
            },
            mir_func,
        ) in std::iter::zip(&self.func_signatures, &self.mir.funcs)
        {
            funcs.push(hir::Func {
                id: hir::FuncId(funcs.len()),
                source_id: map_source(*source_id),
                name: map_name(name),
                generics: generics.iter().map(map_name).collect(),
                params: params
                    .iter()
                    .map(
                        |typed_hir::Param {
                             var_id: _,
                             name,
                             r#type,
                         }| hir::Param {
                            var_id: add_var(*name),
                            name: map_name(name),
                            r#type: map_type(r#type),
                        },
                    )
                    .collect(),
                return_type: return_type.as_ref().map(map_type),
                body: hir::FuncBody::Compiled(mir_func.clone()),
            });
        }
        for type_def in &self.types {
            types.push(match type_def {
                typed_hir::TypeDef::Struct(typed_hir::Struct {
                    type_id: _,
                    source_id,
                    name,
                    generics,
                    fields,
                }) => hir::TypeDef::Struct(hir::Struct {
                    type_id: hir::TypeId(types.len()),
                    source_id: map_source(*source_id),
                    name: map_name(name),
                    generics: generics.iter().map(map_name).collect(),
                    fields: fields
                        .iter()
                        .map(|typed_hir::Field { name, r#type }| hir::Field {
                            name: map_name(name),
                            r#type: map_type(r#type),
                        })
                        .collect(),
                }),
                typed_hir::TypeDef::Enum(typed_hir::Enum {
                    type_id: _,
                    source_id,
                    name,
                    generics,
                    variants,
                }) => hir::TypeDef::Enum(hir::Enum {
                    type_id: hir::TypeId(types.len()),
                    source_id: map_source(*source_id),
                    name: map_name(name),
                    generics: generics.iter().map(map_name).collect(),
                    variants: variants
                        .iter()
                        .map(|typed_hir::Variant { name, payload }| hir::Variant {
                            name: map_name(name),
                            payload: payload.as_ref().map(map_type),
                        })
                        .collect(),
                }),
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
}
