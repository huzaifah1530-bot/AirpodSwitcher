//! Embeds the icon, version info and application manifest into Hop.exe.
//!
//! `res/hop.rc` is a template; the version from Cargo.toml and absolute
//! resource paths are filled in here (passing quoted strings through rc.exe
//! macros on the command line isn't reliable).

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=res/hop.rc");
    println!("cargo:rerun-if-changed=res/hop.ico");
    println!("cargo:rerun-if-changed=res/hop.manifest");
    println!("cargo:rerun-if-changed=src/ui");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts: Vec<u32> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts.resize(4, 0);
    let numeric = parts.iter().map(u32::to_string).collect::<Vec<_>>().join(",");

    let res = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("res");
    let rc_path = |name: &str| res.join(name).display().to_string().replace('\\', "\\\\");
    let template = std::fs::read_to_string(res.join("hop.rc")).expect("res/hop.rc");
    let rc = template
        .replace("{{VERSION_NUM}}", &numeric)
        .replace("{{VERSION}}", &version)
        .replace("{{ICON}}", &rc_path("hop.ico"))
        .replace("{{MANIFEST}}", &rc_path("hop.manifest"));

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("hop.rc");
    std::fs::write(&out, rc).expect("write generated hop.rc");
    embed_resource::compile(&out, embed_resource::NONE).manifest_required().unwrap();
}
