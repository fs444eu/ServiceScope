//! The installers check what they install: SHA-256 of the app EXE (and, for NLightin,
//! of every file of the bundled OpenRGB) is compiled into each setup.exe, where a
//! user's program can't change it. So build the apps first
//! (`cargo build --release -p specscope -p servicescope -p nlightin`) and put OpenRGB
//! in target/openrgb (or OPENRGB_DIR); dist.ps1 does it all.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

use sha2::{Digest, Sha256};

fn sha256(path: &Path) -> String {
    let data = fs::read(path).unwrap_or_else(|e| panic!("{} is missing ({e}): build the apps first (dist.ps1)", path.display()));
    Sha256::digest(&data).iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, String)>) {
    let mut entries: Vec<_> = fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(&p, base, out);
        } else {
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            out.push((format!("OpenRGB/{rel}"), sha256(&p)));
        }
    }
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let release = env::var_os("SETUP_RELEASE_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("target/release"));
    let openrgb = env::var_os("OPENRGB_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("target/openrgb"));
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    let ui = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_library_paths(HashMap::from([("scope".to_string(), ui)]));
    slint_build::compile_with_config("ui/setup.slint", config).unwrap();

    let apps = [
        ("specscope", "SpecScope", "SpecScopeSetup", false),
        ("servicescope", "ServiceScope", "ServiceScopeSetup", false),
        ("nlightin", "NLightin", "NLightinSetup", true),
    ];
    for (id, name, bin, with_openrgb) in apps {
        let exe = release.join(format!("{name}.exe"));
        let mut files = vec![(format!("{name}.exe"), sha256(&exe))];
        println!("cargo:rerun-if-changed={}", exe.display());
        if with_openrgb {
            if !openrgb.join("OpenRGB.exe").is_file() {
                panic!("{} has no OpenRGB.exe: put the OpenRGB release there (dist.ps1)", openrgb.display());
            }
            walk(&openrgb, &openrgb, &mut files);
            println!("cargo:rerun-if-changed={}", openrgb.display());
        }
        let mut code = String::from("&[\n");
        for (path, hash) in &files {
            let _ = writeln!(code, "    ({path:?}, {hash:?}),");
        }
        code.push(']');
        fs::write(out.join(format!("manifest_{id}.rs")), code).unwrap();

        buildkit::windows_resources_for(
            &buildkit::Resources {
                product: &format!("{name} Setup"),
                description: &format!("{name} Setup"),
                version: env!("CARGO_PKG_VERSION"),
                file_name: "setup.exe",
                svg: &fs::read_to_string(root.join(format!("assets/logos/{id}.svg"))).unwrap(),
                admin: false,
            },
            bin,
        );
    }
    println!("cargo:rerun-if-env-changed=SETUP_RELEASE_DIR");
    println!("cargo:rerun-if-env-changed=OPENRGB_DIR");
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=lang");
    println!("cargo:rerun-if-changed=../ui");
    println!("cargo:rerun-if-changed=../../assets");
}
