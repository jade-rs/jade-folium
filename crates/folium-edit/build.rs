use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=src/Edit.swift");
    let helper = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("folium-edit-pdf");
    assert!(
        Command::new("swiftc")
            .args(["src/Edit.swift", "-o"])
            .arg(&helper)
            .status()
            .expect("Xcode is required")
            .success()
    );
    println!("cargo:rustc-env=EDIT_HELPER={}", helper.display());
}
