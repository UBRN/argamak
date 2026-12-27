//! Builds every `knowledge/<brand>/<family>.toml` into the program, so that adding a car needs no
//! code. The files are read and checked by `src/knowledge`.

use std::path::{Path, PathBuf};
use std::{env, fs};

fn sorted(dir: &Path) -> Vec<PathBuf> {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()));
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

fn main() {
    println!("cargo::rerun-if-changed=knowledge");
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("knowledge");
    let brands = sorted(&root).into_iter().filter(|path| path.is_dir());
    let families = brands.flat_map(|brand| sorted(&brand));
    let mut code = String::from("const FILES: &[(&str, &str)] = &[\n");
    for file in families.filter(|path| path.extension().is_some_and(|e| e == "toml")) {
        let name = file.strip_prefix(&root).unwrap().to_str().unwrap();
        code += &format!(
            "    ({name:?}, include_str!({:?})),\n",
            file.to_str().unwrap()
        );
    }
    code += "];\n";
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("families.rs");
    fs::write(out, code).unwrap();
}
