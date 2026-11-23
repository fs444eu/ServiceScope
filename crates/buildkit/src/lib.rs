//! Build-script helpers shared by the apps and the installer.
//!
//! * [`png`] / [`ico`]: the logo SVG (one geometry for the app and the EXE icon)
//!   rendered with resvg.
//! * [`windows_resources`]: icon + VERSIONINFO + application manifest compiled with
//!   windres (GNU) or rc (MSVC) and linked into the EXE.

use std::fs;
use std::path::{Path, PathBuf};

/// The SVG rendered at `size` x `size` as PNG bytes.
pub fn png(svg: &str, size: u32) -> Vec<u8> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(svg, &opt).expect("logo SVG");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
    let k = size as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pixmap.as_mut());
    pixmap.encode_png().unwrap()
}

/// A multi-size .ico (PNG entries, Windows Vista and later).
pub fn ico(svg: &str, sizes: &[u32]) -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&s| (s, png(svg, s))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // icon
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        out.extend_from_slice(data);
    }
    out
}

/// What goes into the EXE's version resource and manifest.
pub struct Resources<'a> {
    /// ProductName — the installer checks it ("SpecScope").
    pub product: &'a str,
    pub description: &'a str,
    /// "0.1.0"
    pub version: &'a str,
    pub file_name: &'a str,
    /// The logo SVG for the icon.
    pub svg: &'a str,
    /// requireAdministrator in the manifest (UAC prompt on start).
    pub admin: bool,
}

fn rc_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\"\"")
}

/// Write icon + manifest + .rc into OUT_DIR and link them into the EXE.
pub fn windows_resources(r: &Resources) {
    write_resources(r, "app", None);
}

/// The same for one binary of a package that builds several (the installers): each
/// gets its own icon, version resource and manifest.
pub fn windows_resources_for(r: &Resources, bin: &str) {
    write_resources(r, bin, Some(bin));
}

fn write_resources(r: &Resources, stem: &str, bin: Option<&str>) {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico_path = out.join(format!("{stem}.ico"));
    fs::write(&ico_path, ico(r.svg, &[16, 20, 24, 32, 40, 48, 64, 128, 256])).unwrap();
    let level = if r.admin { "requireAdministrator" } else { "asInvoker" };
    let manifest = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="bpsx444.{product}" version="{v4}" processorArchitecture="*"/>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="{level}" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
  </windowsSettings></application>
</assembly>
"#,
        product = r.product,
        v4 = version4(r.version),
    );
    let manifest_path = out.join(format!("{stem}.manifest"));
    fs::write(&manifest_path, manifest).unwrap();
    let nums = version4(r.version).replace('.', ",");
    let rc = format!(
        r#"1 ICON "{ico}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {nums}
PRODUCTVERSION {nums}
FILEFLAGSMASK 0x3f
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "bpsx444"
      VALUE "FileDescription", "{description}"
      VALUE "FileVersion", "{v4}"
      VALUE "LegalCopyright", "bpsx444"
      VALUE "OriginalFilename", "{file}"
      VALUE "ProductName", "{product}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        ico = rc_path(&ico_path),
        manifest = rc_path(&manifest_path),
        description = rc_escape(r.description),
        product = rc_escape(r.product),
        file = rc_escape(r.file_name),
        version = r.version,
        v4 = version4(r.version),
    );
    let rc_file = out.join(format!("{stem}.rc"));
    fs::write(&rc_file, rc).unwrap();
    match bin {
        None => embed_resource::compile(&rc_file, embed_resource::NONE).manifest_required().unwrap(),
        Some(b) => embed_resource::compile_for(&rc_file, [b], embed_resource::NONE).manifest_required().unwrap(),
    }
    drop_gcc_default_manifest(&out);
}

/// MinGW GCC links its own default-manifest.o (asInvoker only) into every EXE; next to
/// ours ld keeps both under the same id ("multiple non-default manifests") and Windows
/// may read the wrong one. Link with a specs file whose endfile leaves it out.
fn drop_gcc_default_manifest(out: &Path) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu") || DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Ok(dump) = std::process::Command::new("gcc").arg("-dumpspecs").output() else { return };
    let specs = String::from_utf8_lossy(&dump.stdout);
    let mut lines = specs.lines();
    let Some(endfile) = lines.by_ref().find(|l| *l == "*endfile:").and_then(|_| lines.next()) else { return };
    let without = endfile.replace("%{!shared:%:if-exists(default-manifest.o%s)}", "");
    if without == endfile {
        return;
    }
    let path = out.join("no-default-manifest.specs");
    fs::write(&path, format!("*endfile:\n{without}\n\n")).unwrap();
    println!("cargo:rustc-link-arg-bins=-specs={}", rc_path(&path));
}

fn rc_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// "0.1.0" -> "0.1.0.0"
pub fn version4(v: &str) -> String {
    let mut parts: Vec<String> = v.split('.').map(|p| p.chars().filter(|c| c.is_ascii_digit()).collect::<String>()).collect();
    parts.retain(|p| !p.is_empty());
    while parts.len() < 4 {
        parts.push("0".into());
    }
    parts[..4].join(".")
}
