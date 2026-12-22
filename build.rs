//! Puts the icon, the version and the manifest into the Windows exe. Other systems need nothing.
//!
//! With the GNU tools it calls `windres` itself, in the output folder and with bare file names:
//! it can't read paths with spaces, and a project's folder may have one.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// `asInvoker` matters: Windows asks for an administrator's rights before it starts a program
/// that is called "setup" and says nothing about them.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Perron" version="VERSION.0"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 and 11 -->
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    </windowsSettings>
  </application>
</assembly>
"#;

/// The version without what may follow it, as in `1.0.0-beta.1`: Windows wants bare numbers here.
const NUMBERS: &str =
    concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"), ".", env!("CARGO_PKG_VERSION_PATCH"));

/// `folder` stands before the files' names: empty, or a path with a slash at its end.
fn script(folder: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let numbers = NUMBERS.replace('.', ",");
    format!(
        r#"1 ICON "{folder}perron.ico"
1 24 "{folder}perron.manifest"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "Perron contributors"
      VALUE "FileDescription", "Perron"
      VALUE "ProductName", "Perron"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}

fn compile_with_windres(out: &Path) {
    fs::write(out.join("perron.rc"), script("")).expect("the output folder is writable");
    let done = Command::new("windres")
        .current_dir(out)
        .args(["-i", "perron.rc", "-O", "coff", "-o", "perron.res.o"])
        .status()
        .expect("windres comes with the MinGW tools that link this program");
    assert!(done.success(), "windres failed");
    println!("cargo:rustc-link-arg-bins={}", out.join("perron.res.o").display());
    // GCC adds a `default-manifest.o` of its own to every program, and an exe can have only one
    // manifest. It looks in the folder named by `-B` first, and finds an empty library there.
    let instead = out.join("instead");
    fs::create_dir_all(&instead).expect("the output folder is writable");
    fs::write(instead.join("default-manifest.o"), "!<arch>\n").expect("the output folder is writable");
    // GCC would tear this path apart at a space, so it is named from the project's folder, where
    // cargo starts the linker. If a space is left, the linker only warns about two manifests.
    let project = env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it");
    let instead = instead.strip_prefix(&project).unwrap_or(&instead).display().to_string();
    if !instead.contains(' ') {
        println!("cargo:rustc-link-arg-bins=-B{instead}");
    }
}

/// Microsoft's own `rc.exe`, which the crate finds in the installed Windows SDK.
fn compile_with_rc(out: &Path) {
    let file = out.join("perron.rc");
    let folder = format!("{}/", out.display().to_string().replace('\\', "/"));
    fs::write(&file, script(&folder)).expect("the output folder is writable");
    let mut resource = winresource::WindowsResource::new();
    resource.set_resource_file(&file.display().to_string());
    resource.compile_for("perron").expect("rc.exe comes with the Windows SDK that links this program");
}

fn main() {
    println!("cargo:rerun-if-changed=assets/perron.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets it"));
    fs::copy("assets/perron.ico", out.join("perron.ico")).expect("the icon is in the project");
    let manifest = MANIFEST.replace("VERSION", NUMBERS);
    fs::write(out.join("perron.manifest"), manifest).expect("the output folder is writable");
    match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => compile_with_rc(&out),
        _ => compile_with_windres(&out),
    }
}
