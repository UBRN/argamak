//! The `argamak` program. Everything it does is in the library.

fn main() -> std::process::ExitCode {
    argamak::app::cli::main()
}
