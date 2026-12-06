use std::{collections::HashMap, env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-env-changed=SALATI_PRIVATE_FONT_DIR");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Manifest directory"));
    // One font for every Arabic and Latin role: Alexandria (OFL); no other
    // font is supported.
    assert!(
        env::var_os("SALATI_PRIVATE_FONT_DIR").is_none(),
        "SALATI_PRIVATE_FONT_DIR is no longer supported: Salati uses Alexandria only"
    );
    let mut imports = String::new();
    for name in ["Alexandria-Regular.ttf", "Alexandria-SemiBold.ttf"] {
        let file = root.join("assets/fonts").join(name);
        imports.push_str(&format!(
            "import {:?};\n",
            file.to_string_lossy().replace('\\', "/")
        ));
    }
    imports.push_str(
        r#"export global Typography {
        out property <string> latin: "Alexandria";
        out property <string> title-ar: "Alexandria";
        out property <string> body-ar: "Alexandria";
        out property <string> ui-ar: "Alexandria";
        out property <string> number-ar: "Alexandria";
    }"#,
    );
    let generated =
        PathBuf::from(env::var_os("OUT_DIR").expect("Build directory")).join("typography.slint");
    fs::write(&generated, imports).expect("Typography configuration");
    let config = slint_build::CompilerConfiguration::new()
        .with_library_paths(HashMap::from([("typography".into(), generated)]))
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI compilation failed");
}
