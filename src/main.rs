use std::process::exit;

use clap::Parser;
use inne::*;

#[derive(clap::Parser)]
#[command(name = "Inne")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(about = "Compiler for the Inne programming language", long_about = None)]
struct Args {
    #[arg(long)]
    emit: Option<CompilationStage>,
    // TODO: commands: check, fmt
}

// TODO: display general diagnostics through ariadne as well
// TODO: do not immediately return from main() when any errors are encountered

fn main() {
    let args = Args::parse();

    use inne::simple::*;

    if let Some(()) = (|| {
        let root_path = find_project_root()?;
        let project = read_project(&root_path)?;
        let mut ctx = Context::new();
        let state_config = match args.emit {
            Some(stage) => CompilationStateConfig::only_stage(stage),
            None => CompilationStateConfig::only_mir(),
        };
        let state = match project.compile_to_state(&mut ctx, state_config) {
            Ok(ok) => ok,
            Err(err) => {
                eprintln!("Project error: {}", err);
                return None;
            }
        };
        if let Some(stage) = args.emit {
            eprint_errors(&ctx, &state.errors);
            match stage {
                CompilationStage::Sources => todo!(),
                CompilationStage::Tokens => todo!(),
                CompilationStage::Ast => todo!(),
                CompilationStage::Hir => todo!(),
                CompilationStage::TypedHir => todo!(),
                CompilationStage::Mir => match state.mir {
                    Some(mir) => println!("{}", mir),
                    None => println!("<unrecoverable>"),
                },
            }
            return Some(());
        }
        if !state.errors.is_empty() {
            eprint_errors(&ctx, &state.errors);
            return None;
        }
        Interpreter::run(&state.mir.unwrap());
        Some(())
    })() {
        exit(0)
    } else {
        exit(1)
    }
}
