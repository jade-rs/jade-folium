use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=src/Pdf.swift");
    let helper = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("folium-pdf");
    assert!(
        Command::new("swiftc")
            .args(["src/Pdf.swift", "-o"])
            .arg(&helper)
            .status()
            .expect("Xcode is required")
            .success()
    );
    println!("cargo:rustc-env=PDF_HELPER={}", helper.display());
}
