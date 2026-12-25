use std::{path::Path, process::exit};

use clap::Parser;
use inne::*;

#[derive(clap::Parser)]
#[command(name = "Inne")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(about = "Compiler for the Inne programming language", long_about = None)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,

    #[arg(long)]
    emit: Option<CompilationStage>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Creates a new Inne project with the given name
    New { name: String },
    /// Creates a new Inne project in the current directory
    Init,
    // TODO: commands: check, fmt
}

// TODO: display general diagnostics through ariadne as well
// TODO: do not immediately return from main() when any errors are encountered

fn run(args: &Args) -> bool {
    use inne::simple::*;

    (|| {
        let root_path = find_project_root()?;
        let project = read_project(&root_path)?;
        let mut ctx = Context::new();
        let state_config = match args.emit {
            Some(stage) => CompilationStateConfig::only_stage(stage),
            None => CompilationStateConfig::only_mir(),
        };
        let state = match project.compile(&mut ctx, None::<&Path>, state_config) {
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
    })()
    .is_some()
}

fn init() -> bool {
    let current_dir = match std::env::current_dir() {
        Ok(ok) => ok,
        Err(err) => {
            eprintln!("Failed to get the current directory: {err}");
            return false;
        }
    };
    match init_project(current_dir) {
        // TODO: also initialize git repo (and prompt if git is not installed)
        Ok(()) => true,
        Err(err) => {
            eprintln!("Failed to initialize project: {err}");
            false
        }
    }
}

fn main() {
    let args = Args::parse();

    let success = match args.command {
        Some(Command::New { ref name }) => match create_project(name) {
            Ok(()) => true,
            Err(err) => {
                eprintln!("Failed to create new project: {err}");
                false
            }
        },
        Some(Command::Init) => init(),
        None => run(&args),
    };
    match success {
        true => exit(0),
        false => exit(1),
    }
}
