use std::process::exit;

use clap::Parser;
use inne::*;

#[derive(clap::Parser)]
#[command(name = "Inne")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(about = "Compiler for the Inne programming language", long_about = None)]
struct Args {
    // TODO: commands: check, fmt, print=Ir::{Tokens, Ast, Hir, TypedHir, Mir}
}

// TODO: display general diagnostics through ariadne as well
// TODO: do not immediately return from main() when any errors are encountered

fn main() {
    let _args = Args::parse();

    use inne::simple::*;

    if let Some(()) = (|| {
        let root_path = find_project_root()?;
        let project = read_project(&root_path)?;
        let mut ctx = Context::new();
        let (maybe_package, errors) = match project.compile(&mut ctx) {
            Ok(ok) => ok,
            Err(err) => {
                eprintln!("Project error: {}", err);
                return None;
            }
        };
        if !errors.is_empty() {
            eprint_errors(&ctx, &errors);
            return None;
        }
        let package = maybe_package?;
        Interpreter::run(&package.mir);
        Some(())
    })() {
        exit(0)
    } else {
        exit(1)
    }
}
