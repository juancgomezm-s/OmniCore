//! Embed the product identity in Windows Explorer's executable properties.
use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts: Vec<&str> = version.split('.').collect();
    parts.resize(4, "0");
    let numbers = parts.join(",");
    let source = out.join("omnidesktop-control.rc");
    let resource = out.join("omnidesktop-control.res");
    fs::write(
        &source,
        format!(
            r#"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 1
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "0C0A04B0"
  BEGIN
   VALUE "FileDescription", "OmniDesktop Control - Control de escritorio para Claude y Codex\0"
   VALUE "FileVersion", "{version}\0"
   VALUE "InternalName", "omnidesktop-control\0"
   VALUE "OriginalFilename", "omnidesktop-control.exe\0"
   VALUE "ProductName", "OmniDesktop Control\0"
   VALUE "ProductVersion", "{version}\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x0C0A, 1200
 END
END
"#
        ),
    )
    .unwrap();
    let kit = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                env::var_os("ProgramFiles(x86)").unwrap_or("C:\\Program Files (x86)".into()),
            )
            .join("Windows Kits/10")
        });
    let mut tools: Vec<PathBuf> = fs::read_dir(kit.join("bin"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    tools.sort();
    let compiler = tools.pop().unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(compiler)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg(&source)
        .status()
        .expect("Windows SDK rc.exe is required to embed product metadata");
    assert!(
        status.success(),
        "Windows product resource compilation failed"
    );
    println!("cargo:rustc-link-arg-bins={}", resource.display());
}
