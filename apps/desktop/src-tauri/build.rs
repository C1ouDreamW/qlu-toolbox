use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build-info.json");
    let destination = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let contents = match fs::read("build-info.json") {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => b"null".to_vec(),
        Err(error) => return Err(error),
    };
    fs::write(destination.join("build-info.json"), contents)?;
    let manifest = tauri_build::AppManifest::new().commands(&[
        "desktop_invoke",
        "desktop_diagnostics",
        "clear_school_login",
        "desktop_network",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .map_err(io::Error::other)?;
    Ok(())
}
