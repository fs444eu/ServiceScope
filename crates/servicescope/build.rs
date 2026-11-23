use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let ui = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_library_paths(HashMap::from([("scope".to_string(), ui)]));
    slint_build::compile_with_config("ui/app.slint", config).unwrap();
    buildkit::windows_resources(&buildkit::Resources {
        product: "ServiceScope",
        description: "ServiceScope - Windows services viewer and manager",
        version: env!("CARGO_PKG_VERSION"),
        file_name: "ServiceScope.exe",
        svg: include_str!("../../assets/logos/servicescope.svg"),
        admin: false,
    });
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=../ui");
    println!("cargo:rerun-if-changed=../../assets");
}
