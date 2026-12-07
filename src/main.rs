use std::process::exit;

use clap::Parser;
use inne::*;

#[derive(clap::Parser)]
#[command(name = "Inne")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(about = "Compiler for the Inne programming language", long_about = None)]
struct Args {
    /// The IR to emit for compiler debugging purposes.
    #[arg(long)]
    emit: Option<Ir>,
    // TODO: fmt command
}

#[derive(clap::ValueEnum, Clone, PartialEq, Eq)]
enum Ir {
    Tokens,
    Ast,
    Hir,
    TypedHir,
    Mir,
}

// TODO: display general diagnostics through ariadne as well
// TODO: do not immediately return from main() when any errors are encountered

fn main() {
    let args = Args::parse();

    use inne::simple::*;

    if let Some(()) = (|| {
        let mut ctx = Context::new();
        let root_path = find_project_root()?;
        let (_, modules, config) = read_project(&root_path)?;
        let dependencies = config.as_ref().map(load_dependencies).unwrap_or(Vec::new());
        let mut asts = Vec::new();
        for source in modules {
            let path = source.path.clone();
            let source_id = ctx.sources.add(source);
            let tokens = construct_tokens(&mut ctx, source_id)?;
            if args.emit == Some(Ir::Tokens) {
                ctx.with(|| {
                    eprintln!("Tokens for file '{}':", path);
                    for (token, span) in &tokens {
                        println!("{:<30} at {span}", format!("{:?}", token));
                    }
                });
                return Some(());
            }
            let ast = construct_ast(&ctx, tokens)?;
            if args.emit == Some(Ir::Ast) {
                todo!();
            }
            asts.push((source_id, ast));
        }
        let ast_modules = asts.iter().map(|(source, ast)| (*source, ast));
        let hir = construct_hir(&ctx, ast_modules, &dependencies)?;
        if args.emit == Some(Ir::Hir) {
            println!("{}", hir);
            return Some(());
        }
        let typed_hir = construct_typed_hir(&ctx, hir)?;
        if args.emit == Some(Ir::TypedHir) {
            todo!();
        }
        let mir = construct_mir(&ctx, &typed_hir)?;
        if args.emit == Some(Ir::Mir) {
            println!("{}", mir);
            return Some(());
        }
        Interpreter::run(&mir);
        Some(())
    })() {
        exit(0)
    } else {
        exit(1)
    }
}
