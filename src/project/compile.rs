use std::collections::HashMap;

use super::*;

#[derive(Default)]
pub struct CompilationState {
    /// `Some` if `keep_tokens` is set in the config.
    /// For each source, if tokenization resulted in a valid list of tokens,
    /// then there is an entry for it in the hashmap.
    pub tokens: Option<HashMap<ModulePath, Vec<SpannedToken>>>,
    /// `Some` if `keep_asts` is set in the config.
    /// For each source, if parsing resulted in a valid AST,
    /// then there is an entry for it in the hashmap.
    pub asts: Option<HashMap<ModulePath, Ast>>,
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
        target_dir: Option<impl AsRef<Path>>,
        project: Project,
        config: CompilationStateConfig,
    ) -> Result<Self, PrecompileError> {
        let mut _self = Self::default();
        let target_dir = target_dir
            .map(|path| path.as_ref().to_path_buf())
            .or_else(|| std::env::var_os("INNE_TARGET_DIR").map(Into::into))
            .unwrap_or_else(|| project.path.join("target"));
        _self.fill(ctx, &target_dir, project, config)?;
        Ok(_self)
    }

    #[must_use]
    fn fill(
        &mut self,
        ctx: &mut Context,
        target_dir: &Path,
        project: Project,
        config: CompilationStateConfig,
    ) -> Result<(), PrecompileError> {
        let project_dir = match project.path.into_string() {
            Ok(string) => string,
            Err(path) => return Err(PrecompileError::ProjectPathIsNotUtf8 { path }),
        };
        let (dependencies, errors) = compile_dependencies(ctx, target_dir, &project.config)?;
        self.errors = errors;
        if !self.errors.is_empty() {
            return Ok(());
        }
        macro_rules! return_if_stage {
            ($stage:ident) => {
                if config.final_stage == CompilationStage::$stage {
                    return Ok(());
                }
            };
        }
        macro_rules! r#try {
            // Adds errors to all_errors and returns if the operation fails.
            ($expr:expr) => {{
                let (maybe, errors) = $expr;
                self.errors.extend(errors);
                match maybe {
                    Some(value) => value,
                    None => return Ok(()),
                }
            }};
        }
        return_if_stage!(Sources);
        let mut asts = Vec::new();
        for source in project.sources {
            let path = source.module_path.clone();
            let source_id = ctx.sources.add(source);
            let tokens = r#try!(crate::lex(ctx, source_id));
            if config.keep_tokens {
                // TODO: remove this unnecessary clone
                self.tokens
                    .get_or_insert_default()
                    .insert(path.clone(), tokens.clone());
            }
            if config.final_stage == CompilationStage::Tokens {
                continue;
            }
            let ast = r#try!(crate::parse(ctx, source_id, tokens));
            if config.keep_asts {
                // TODO: remove this unnecessary clone
                self.asts.get_or_insert_default().insert(path, ast.clone());
            }
            asts.push((source_id, ast));
        }
        return_if_stage!(Tokens);
        return_if_stage!(Ast);
        let ast_refs = asts.iter().map(|(source, ast)| (*source, ast));
        let hir = r#try!(crate::construct_hir(ctx, ast_refs, &dependencies));
        if config.keep_hir {
            // TODO: remove this unnecessary clone (if final_stage < TypedHir)
            self.hir = Some(hir.clone());
        }
        return_if_stage!(Hir);
        let typed_hir = r#try!(crate::construct_typed_hir(ctx, hir));
        if config.keep_typed_hir {
            // TODO: remove this unnecessary clone
            self.typed_hir = Some(typed_hir.clone());
        }
        return_if_stage!(TypedHir);
        // NOTE: When distributing a built executable binary to other devices
        //       (which is currently unimplemented), using project.path will
        //       not work as PROJECT_DIR builtin, since that is only a valid
        //       path on the current device.
        //       Instead, the path should be derived from the path to the executable.
        let mir = r#try!(crate::construct_mir(ctx, &typed_hir, project_dir));
        if config.keep_mir {
            self.mir = Some(mir);
        }
        return_if_stage!(Mir);
        Ok(())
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
