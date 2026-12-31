use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    // Both the toolbox and Orbit use crate::desktop::Window for different
    // models. Scope only Orbit's crate imports, never its behavior or tests.
    let src = PathBuf::from(r"..\..\workspaces\orbit\src");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for file in ["project.rs", "restore.rs", "favorites.rs"] {
        let path = src.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let source = fs::read_to_string(path)?;
        assert_eq!(source.matches("use crate::").count(), 1);
        let scoped = source.replacen("use crate::", "use crate::orbit::", 1);
        fs::write(out.join(file), scoped)?;
    }
    let windows = src.join(r"favorites\windows.rs");
    println!("cargo:rerun-if-changed={}", windows.display());
    fs::copy(windows, out.join("windows.rs"))?;
    Ok(())
}
