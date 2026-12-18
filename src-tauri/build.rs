fn main() {
    tauri_build::build();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        build_install_guard();
        // The updater probe is copied by itself to the standard-user fixture.
        println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-examples=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
}

// WiX embeds this DLL in its Binary table. Compile it beside the application
// so both "tauri build" and a later "tauri bundle" use the same target.
// The bundler also ships every `*.dll` beside the application as an installed
// file; the `.bin` name keeps this installer-only payload out of the program
// directory while the WiX template can still derive its path.
fn build_install_guard() {
    use std::{env, path::PathBuf, process::Command};
    let source = "windows/install_guard.rs";
    println!("cargo:rerun-if-changed={source}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let profile = out.ancestors().nth(3).expect("Cargo profile directory");
    // An output of an earlier build would still be picked up and installed.
    let _ = std::fs::remove_file(profile.join("remova.exe.guard.dll"));
    let status = Command::new(env::var_os("RUSTC").unwrap())
        .args([
            "--crate-type=cdylib",
            "--edition=2021",
            "-Copt-level=s",
            "-Cpanic=abort",
        ])
        .arg("--target")
        .arg(env::var_os("TARGET").unwrap())
        .arg(source)
        .arg("-o")
        .arg(profile.join("remova.exe.guard.bin"))
        .status()
        .expect("compile the Windows Installer directory check");
    assert!(status.success(), "failed to build the MSI directory check");
}
