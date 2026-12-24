use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn rc_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn rc_escape(text: &str) -> String {
    text.replace('"', "\"\"")
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/twinkle.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_DESCRIPTION");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let major: u16 = env::var("CARGO_PKG_VERSION_MAJOR")
        .expect("CARGO_PKG_VERSION_MAJOR")
        .parse()
        .expect("valid major version");
    let minor: u16 = env::var("CARGO_PKG_VERSION_MINOR")
        .expect("CARGO_PKG_VERSION_MINOR")
        .parse()
        .expect("valid minor version");
    let patch: u16 = env::var("CARGO_PKG_VERSION_PATCH")
        .expect("CARGO_PKG_VERSION_PATCH")
        .parse()
        .expect("valid patch version");
    let description = env::var("CARGO_PKG_DESCRIPTION")
        .unwrap_or_else(|_| "A tiny native Windows tray app for DDC/CI monitor brightness".into());

    let manifest_template =
        fs::read_to_string(manifest_dir.join("assets/app.manifest")).expect("read app.manifest");
    let synced_manifest = manifest_template.replace(
        "version=\"1.0.0.0\"",
        &format!("version=\"{major}.{minor}.{patch}.0\""),
    );
    let generated_manifest = out_dir.join("app.manifest");
    fs::write(&generated_manifest, synced_manifest).expect("write generated app.manifest");

    let icon_path = rc_path(&manifest_dir.join("assets/twinkle.ico"));
    let manifest_path = rc_path(&generated_manifest);
    let escaped_desc = rc_escape(&description);
    let escaped_ver = rc_escape(&version);

    let rc_content = format!(
        r#"1 ICON "{icon_path}"
1 24 "{manifest_path}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x00040004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Rofii\0"
            VALUE "FileDescription", "{escaped_desc}\0"
            VALUE "FileVersion", "{escaped_ver}\0"
            VALUE "InternalName", "twinkle-lite\0"
            VALUE "LegalCopyright", "Copyright (c) 2026 Rofii\0"
            VALUE "OriginalFilename", "twinkle-lite.exe\0"
            VALUE "ProductName", "Twinkle Lite\0"
            VALUE "ProductVersion", "{escaped_ver}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );

    let generated_rc = out_dir.join("twinkle-lite.rc");
    fs::write(&generated_rc, rc_content).expect("write generated twinkle-lite.rc");

    embed_resource::compile(&generated_rc, embed_resource::NONE)
        .manifest_optional()
        .expect("embed Windows resources");
}
