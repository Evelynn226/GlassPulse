fn main() {
    // Embed a dedicated task executable with no UI, configuration parser or
    // command-line actions. The installer never copies code from beside the EXE.
    for file in [
        "src/reader.rs",
        "src/temperature.rs",
        "vendor/pawnio/IntelMSR.bin",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let status = std::process::Command::new(std::env::var_os("RUSTC").unwrap())
        .args(["src/reader.rs", "--edition=2024", "--target"])
        .arg(std::env::var_os("TARGET").unwrap())
        .args(["-Copt-level=s", "-Cpanic=abort", "-Cstrip=symbols", "-o"])
        .arg(out.join("GlassPulseReader.exe"))
        .status()
        .expect("compile temperature reader");
    assert!(status.success(), "temperature reader build failed");
    embed_resource::compile("pulse.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
    println!("cargo:rerun-if-changed=pulse.ico");
}
