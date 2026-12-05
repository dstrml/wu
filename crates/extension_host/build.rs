use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let interfaces = PathBuf::from("../extension_api/wit");
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?);
    println!("cargo:rerun-if-changed={}", interfaces.display());
    for version in ["since_v0.1.0", "since_v0.8.0"] {
        let settings = PathBuf::from(version).join("settings.rs");
        fs::create_dir_all(output.join(version))?;
        fs::copy(interfaces.join(&settings), output.join(settings))?;
    }
    Ok(())
}
