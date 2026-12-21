use std::collections::HashMap;

use super::*;

#[derive(Default)]
pub struct CompilationState {
    /// `Some` if `keep_sources` is set in the config.
    pub sources: Option<Vec<Source>>,
    /// `Some` if `keep_tokens` is set in the config.
    /// For each source, if tokenization resulted in a valid list of tokens,
    /// then there is an entry for it in the hashmap.
    pub tokens: Option<HashMap<String, Vec<SpannedToken>>>,
    /// `Some` if `keep_asts` is set in the config.
    /// For each source, if parsing resulted in a valid AST,
    /// then there is an entry for it in the hashmap.
    pub asts: Option<HashMap<String, Ast>>,
    /// `Some` if `keep_hir` is set in the config and converting the ASTs to HIR resulted
    /// in a valid HIR.
    pub hir: Option<Hir>,
    /// `Some` if `keep_typed_hir` is set in the config and converting the HIR to Typed-HIR
    /// resulted in a valid Typed-HIR.
    pub typed_hir: Option<TypedHir>,
    /// `Some` if `keep_mir` is set in the config.
    pub mir: Option<Mir>,
    /// There may be errors even if other components are set, as error recovery may have been used.
    pub errors: Vec<Error>,
}

impl CompilationState {
    pub fn compile(
        ctx: &mut Context,
        project: Project,
        config: CompilationStateConfig,
    ) -> Result<Self, PrecompileError> {
        let mut _self = Self::default();
        let (dependencies, errors) = compile_dependencies(ctx, &project.config)?;
        _self.errors = errors;
        if !_self.errors.is_empty() {
            return Ok(_self);
        }
        macro_rules! return_if_stage {
            ($stage:ident) => {
                if config.final_stage == CompilationStage::$stage {
                    return Ok(_self);
                }
            };
        }
        macro_rules! r#try {
            // Adds errors to all_errors and returns if the operation fails.
            ($expr:expr) => {{
                let (maybe, errors) = $expr;
                _self.errors.extend(errors);
                match maybe {
                    Some(value) => value,
                    None => return Ok(_self),
                }
            }};
        }
        if config.keep_sources {
            // TODO: remove this unnecessary clone
            _self.sources = Some(project.sources.clone());
        }
        return_if_stage!(Sources);
        let mut asts = Vec::new();
        for source in project.sources {
            let path = source.path.clone();
            let source_id = ctx.sources.add(source);
            let tokens = r#try!(crate::lex(ctx, source_id));
            if config.keep_tokens {
                // TODO: remove this unnecessary clone
                _self
                    .tokens
                    .get_or_insert_default()
                    .insert(path.clone(), tokens.clone());
            }
            if config.final_stage == CompilationStage::Tokens {
                continue;
            }
            let ast = r#try!(crate::parse(ctx, tokens));
            if config.keep_asts {
                // TODO: remove this unnecessary clone
                _self.asts.get_or_insert_default().insert(path, ast.clone());
            }
            asts.push((source_id, ast));
        }
        return_if_stage!(Tokens);
        return_if_stage!(Ast);
        let ast_refs = asts.iter().map(|(source, ast)| (*source, ast));
        let hir = r#try!(crate::construct_hir(ctx, ast_refs, &dependencies));
        if config.keep_hir {
            // TODO: remove this unnecessary clone (if final_stage < TypedHir)
            _self.hir = Some(hir.clone());
        }
        return_if_stage!(Hir);
        let typed_hir = r#try!(crate::construct_typed_hir(ctx, hir));
        if config.keep_typed_hir {
            // TODO: remove this unnecessary clone
            _self.typed_hir = Some(typed_hir.clone());
        }
        return_if_stage!(TypedHir);
        let mir = r#try!(crate::construct_mir(ctx, &typed_hir));
        if config.keep_mir {
            _self.mir = Some(mir);
        }
        return_if_stage!(Mir);
        Ok(_self)
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub struct CompilationStateConfig {
    // TODO: change to bitflags
    pub keep_sources: bool,
    pub keep_tokens: bool,
    pub keep_asts: bool,
    pub keep_hir: bool,
    pub keep_typed_hir: bool,
    pub keep_mir: bool,
    pub final_stage: CompilationStage,
}

impl CompilationStateConfig {
    pub fn only_stage(stage: CompilationStage) -> Self {
        let mut _self = Self {
            final_stage: stage,
            ..Default::default()
        };
        match stage {
            CompilationStage::Sources => _self.keep_sources = true,
            CompilationStage::Tokens => _self.keep_tokens = true,
            CompilationStage::Ast => _self.keep_asts = true,
            CompilationStage::Hir => _self.keep_hir = true,
            CompilationStage::TypedHir => _self.keep_typed_hir = true,
            CompilationStage::Mir => _self.keep_mir = true,
        }
        _self
    }

    pub fn only_hir() -> Self {
        Self {
            keep_hir: true,
            final_stage: CompilationStage::Hir,
            ..Default::default()
        }
    }

    pub fn only_mir() -> Self {
        Self {
            keep_mir: true,
            final_stage: CompilationStage::Mir,
            ..Default::default()
        }
    }

    pub fn typed_hir_and_mir() -> Self {
        Self {
            keep_typed_hir: true,
            keep_mir: true,
            final_stage: CompilationStage::Mir,
            ..Default::default()
        }
    }

    /// Does all the stages that may produce errors,
    /// but does not keep anything (except errors).
    pub fn check() -> Self {
        Self {
            final_stage: CompilationStage::TypedHir,
            ..Default::default()
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, clap::ValueEnum)]
pub enum CompilationStage {
    /// Read sources from disk without any compilation.
    #[default]
    Sources,
    Tokens,
    Ast,
    Hir,
    TypedHir,
    Mir,
}
