use crate::{
    Hir, Mir, SourceId, Spanned,
    hir::{self, FuncId, Name, Param, Type},
    mir,
};

pub struct Package {
    pub name: String,
    pub funcs: Vec<Func>,
    pub types: Vec<hir::TypeDef>,
}

impl Package {
    pub fn new(name: String, hir: Hir, mir: Mir) -> Self {
        let mut funcs = Vec::with_capacity(hir.funcs.len());
        let mut types = Vec::with_capacity(hir.types.len());

        for (hir_func, mir_func) in std::iter::zip(hir.funcs, mir.funcs) {
            let hir::Func {
                id,
                source_id,
                name,
                generics,
                params,
                return_type,
                body: _,
            } = hir_func;
            funcs.push(Func {
                id,
                source_id,
                name,
                generics,
                params,
                return_type,
                body: mir_func,
            });
        }
        for hir_type in hir.types {
            types.push(hir_type);
        }
        Self { name, funcs, types }
    }
}

pub struct Func {
    pub id: FuncId,
    pub source_id: SourceId,
    pub name: Name,
    pub generics: Vec<Name>,
    pub params: Vec<Param>,
    pub return_type: Option<Spanned<Type>>,
    pub body: mir::Func,
}
