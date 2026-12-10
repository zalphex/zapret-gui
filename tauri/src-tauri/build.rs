use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    // Recent MinGW GCC adds its own default-manifest.o even when a program
    // provides resource #1. Keep the toolchain's other endfile rules intact.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let linker = env::var_os("RUSTC_LINKER").unwrap_or_else(|| "gcc".into());
        if let Ok(output) = Command::new(linker).arg("-dumpspecs").output() {
            let specs = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
            let default_manifest = "%{!shared:%:if-exists(default-manifest.o%s)}";
            if let Some(endfile) = specs
                .split("\n\n")
                .find(|s| s.starts_with("*endfile:") && s.contains(default_manifest))
            {
                let custom =
                    PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("zapretgui-endfile.specs");
                fs::write(
                    &custom,
                    format!("{}\n\n", endfile.replace(default_manifest, "")),
                )
                .unwrap();
                println!("cargo:rustc-link-arg=-specs={}", custom.display());
            }
        }
    }
    println!("cargo:rerun-if-changed=app.manifest");
    let windows = tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("Tauri build");
}
