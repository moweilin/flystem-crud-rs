use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");

    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let rustc_vv = Command::new(&rustc)
        .arg("-vV")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();

    let mut release = "unknown".to_string();
    let mut commit = "unknown".to_string();
    for line in rustc_vv.lines() {
        if let Some(v) = line.strip_prefix("release:") {
            release = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("commit-hash:") {
            let trimmed = v.trim();
            commit = trimmed.chars().take(12).collect();
        }
    }

    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".to_string());
    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());

    let user_id_mode = if std::env::var_os("CARGO_FEATURE_USER_ID_I64").is_some() {
        "i64"
    } else if std::env::var_os("CARGO_FEATURE_USER_ID_STRING").is_some() {
        "string"
    } else {
        "uuid"
    };
    let tenant_id_mode = if std::env::var_os("CARGO_FEATURE_TENANT_ID_I64").is_some() {
        "i64"
    } else if std::env::var_os("CARGO_FEATURE_TENANT_ID_STRING").is_some() {
        "string"
    } else {
        "uuid"
    };

    let fingerprint = format!(
        "flystem-host={pkg_ver}|rustc={release}({commit})|target={target}|user_id={user_id_mode}|tenant_id={tenant_id_mode}"
    );
    let fingerprint_nul = format!("{fingerprint}\\0");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));
    let code = format!(
        "pub const ABI_FINGERPRINT: &str = \"{fingerprint}\";\n\
         pub const ABI_FINGERPRINT_NUL: &[u8] = b\"{fingerprint_nul}\";\n"
    );
    std::fs::write(out_dir.join("abi_fingerprint.rs"), code).expect("write abi_fingerprint.rs");
}
