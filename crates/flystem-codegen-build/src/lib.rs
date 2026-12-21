//! 可复用的零 `flystem-codegen` 依赖 `build.rs` 辅助库。
//!
//! 业务仓只需在 `Cargo.toml` 的 `[build-dependencies]` 中引入 `flystem-codegen-build`，
//! 并将 `build.rs` 写为一行：
//! ```ignore
//! fn main() {
//!     flystem_codegen_build::run();
//! }
//! ```
//!
//! 行为：
//! 1. 自动读取模块级全局配置（优先 `flystem-crud.toml`，不存在则回退 `Cargo.toml` 的 `[package.metadata.flystem]`）；
//! 2. 支持自定义生成目录名（`out_dir`，默认 `"src/crud"`）；
//! 3. 本地存在 `flystem-codegen` CLI 且未设置 `FLYSTEM_CODEGEN_SKIP=1` 时，直接按内容 diff 生成到 `out_dir`（内容未变则不改 mtime，过期实体文件自动清理）；
//! 4. 客户交付环境无 `flystem-codegen` CLI（或设置 `FLYSTEM_CODEGEN_SKIP=1`）时，自动跳过生成直接编译现有 `out_dir/mod.rs`；
//! 5. 自动写入 `$OUT_DIR/flystem_crud_entry.rs`，配合 `flystem_axum::include_crud!()` 零样板接入。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
struct BuildCrudConfig {
    entity_dir: Option<String>,
    entity_dirs: Vec<String>,
    out_dir: String,
    targets: Vec<String>,
    openapi: bool,
    meta_route: Option<String>,
}

impl Default for BuildCrudConfig {
    fn default() -> Self {
        Self {
            entity_dir: None,
            entity_dirs: Vec::new(),
            out_dir: "src/crud".to_string(),
            targets: vec!["axum".to_string()],
            openapi: false,
            meta_route: None,
        }
    }
}

impl BuildCrudConfig {
    fn effective_entity_dirs(&self) -> Vec<String> {
        if !self.entity_dirs.is_empty() {
            return self.entity_dirs.clone();
        }
        if let Some(ref single) = self.entity_dir {
            let trimmed = single.trim();
            if !trimmed.is_empty() {
                return vec![trimmed.to_string()];
            }
        }
        vec!["src".to_string()]
    }
}

/// 在 `build.rs` 中直接调用的零样板入口（自动读取 `CARGO_MANIFEST_DIR`）。
pub fn run() {
    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"),
    );
    run_with_dir(&manifest_dir);
}

/// 指定 crate 根目录执行代码生成调度。
pub fn run_with_dir(manifest_dir: &Path) {
    let cfg = load_config(manifest_dir);
    let export_dir = manifest_dir.join(&cfg.out_dir);
    let export_mod = export_dir.join("mod.rs");

    println!("cargo:rerun-if-changed=flystem-crud.toml");
    println!("cargo:rerun-if-changed=Cargo.toml");
    for dir in cfg.effective_entity_dirs() {
        let abs_dir = manifest_dir.join(&dir);
        emit_rerun_recursive(&abs_dir, &export_dir);
    }
    for dep_src in discover_ffi_dep_src_dirs(manifest_dir) {
        let dep_crud = dep_src.join("crud");
        emit_rerun_recursive(&dep_src, &dep_crud);
    }
    println!("cargo:rerun-if-env-changed=FLYSTEM_CODEGEN_BIN");
    println!("cargo:rerun-if-env-changed=FLYSTEM_CODEGEN_HOME");
    println!("cargo:rerun-if-env-changed=FLYSTEM_CODEGEN_TARGETS");
    println!("cargo:rerun-if-env-changed=FLYSTEM_CODEGEN_OPENAPI");
    println!("cargo:rerun-if-env-changed=FLYSTEM_CODEGEN_SKIP");

    let skip_codegen = env_flag("FLYSTEM_CODEGEN_SKIP");
    let targets = std::env::var("FLYSTEM_CODEGEN_TARGETS")
        .unwrap_or_else(|_| cfg.targets.join(","));
    let openapi = if std::env::var("FLYSTEM_CODEGEN_OPENAPI").is_ok() {
        env_flag("FLYSTEM_CODEGEN_OPENAPI")
    } else {
        cfg.openapi
    };

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));
    let cli = if skip_codegen {
        None
    } else {
        find_codegen_cli(manifest_dir)
    };

    // 默认仅 `--release` 构建时同步更新整个 Java Starter（源码 + 内置原生库），
    // 保证 Java 客户端与 release 原生库严格同步，避免 debug 构建误覆盖。
    let is_release = std::env::var("PROFILE").as_deref() == Ok("release");
    let skip_java = !is_release || std::env::var_os("CARGO_FEATURE_SKIP_JAVA").is_some();
    let skip_native_copy = !is_release;
    if let Some(cli) = cli {
        if cli.is_file() {
            println!("cargo:rerun-if-changed={}", cli.display());
        }
        run_cli(
            &cli,
            manifest_dir,
            &export_dir,
            &targets,
            openapi,
            cfg.meta_route.as_deref(),
            skip_java,
            skip_native_copy,
        );
    } else if !export_mod.exists() {
        panic!(
            "未找到 flystem-codegen CLI（或已设置 FLYSTEM_CODEGEN_SKIP=1）且缺少 {}。\n\
             开发者请先构建/安装 flystem-codegen（或设置 FLYSTEM_CODEGEN_HOME / FLYSTEM_CODEGEN_BIN）。",
            export_mod.display()
        );
    }

    write_entry(&out_dir, &export_mod);
}

fn discover_ffi_dep_src_dirs(manifest_dir: &Path) -> Vec<PathBuf> {
    let Ok(raw) = std::fs::read_to_string(manifest_dir.join("Cargo.toml")) else {
        return Vec::new();
    };
    let Ok(val) = toml::from_str::<toml::Value>(&raw) else {
        return Vec::new();
    };
    let Some(deps) = val.get("dependencies").and_then(|d| d.as_table()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (_name, spec) in deps {
        let Some(tbl) = spec.as_table() else {
            continue;
        };
        let Some(path_str) = tbl.get("path").and_then(|p| p.as_str()) else {
            continue;
        };
        let has_ffi = tbl
            .get("features")
            .and_then(|f| f.as_array())
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("ffi")));
        if !has_ffi {
            continue;
        }
        let dep_src = manifest_dir.join(path_str).join("src");
        if dep_src.is_dir() {
            out.push(dep_src);
        }
    }
    out
}

fn emit_rerun_recursive(dir: &Path, skip_dir: &Path) {
    if !dir.exists() || dir == skip_dir {
        return;
    }
    println!("cargo:rerun-if-changed={}", dir.display());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == skip_dir {
            continue;
        }
        if path.is_dir() {
            emit_rerun_recursive(&path, skip_dir);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn write_entry(out_dir: &Path, mod_rs_path: &Path) {
    let escaped = mod_rs_path.to_string_lossy().replace('\\', "/");
    let content = format!(
        "#[path = \"{escaped}\"]\nmod __crud;\n#[allow(unused_imports)]\npub use __crud::*;\n"
    );
    let entry = out_dir.join("flystem_crud_entry.rs");
    if let Ok(existing) = std::fs::read_to_string(&entry) {
        if existing == content {
            return;
        }
    }
    std::fs::write(&entry, content)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", entry.display()));
}

fn load_config(manifest_dir: &Path) -> BuildCrudConfig {
    let standalone = manifest_dir.join("flystem-crud.toml");
    if let Ok(raw) = std::fs::read_to_string(&standalone) {
        if let Ok(parsed) = toml::from_str::<BuildCrudConfig>(&raw) {
            return parsed;
        }
    }

    let cargo_toml = manifest_dir.join("Cargo.toml");
    if let Ok(raw) = std::fs::read_to_string(&cargo_toml) {
        if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
            if let Some(meta) = val
                .get("package")
                .and_then(|p| p.get("metadata"))
                .and_then(|m| m.get("flystem"))
            {
                if let Ok(parsed) = meta.clone().try_into::<BuildCrudConfig>() {
                    return parsed;
                }
            }
        }
    }

    BuildCrudConfig::default()
}

fn env_flag(key: &str) -> bool {
    std::env::var(key)
        .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE"))
        .unwrap_or(false)
}

fn find_codegen_cli(manifest_dir: &Path) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        "flystem-codegen.exe"
    } else {
        "flystem-codegen"
    };
    if let Ok(explicit) = std::env::var("FLYSTEM_CODEGEN_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }

    let mut candidates = Vec::new();
    for ancestor in manifest_dir.ancestors().take(8) {
        candidates.push(ancestor.join("target/release").join(bin_name));
        candidates.push(ancestor.join("target/debug").join(bin_name));
        candidates.push(ancestor.join("libs/flystem-crud-rs/target/release").join(bin_name));
        candidates.push(ancestor.join("libs/flystem-crud-rs/target/debug").join(bin_name));
        candidates.push(ancestor.join("crates/flystem-codegen/target/release").join(bin_name));
        candidates.push(ancestor.join("crates/flystem-codegen/target/debug").join(bin_name));
        candidates.push(ancestor.join("libs/flystem-codegen/target/release").join(bin_name));
        candidates.push(ancestor.join("libs/flystem-codegen/target/debug").join(bin_name));
        candidates.push(ancestor.join("flystem-codegen/target/release").join(bin_name));
        candidates.push(ancestor.join("flystem-codegen/target/debug").join(bin_name));
    }
    if let Ok(home) = std::env::var("FLYSTEM_CODEGEN_HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join("target/release").join(bin_name));
        candidates.push(h.join("target/debug").join(bin_name));
        candidates.push(h.join(bin_name));
    }
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    if Command::new(bin_name).arg("version").output().is_ok() {
        return Some(PathBuf::from(bin_name));
    }
    None
}

fn run_cli(
    cli: &Path,
    manifest_dir: &Path,
    out_dir: &Path,
    targets: &str,
    openapi: bool,
    meta_route: Option<&str>,
    skip_java: bool,
    skip_native_copy: bool,
) {
    let mut cmd = Command::new(cli);
    cmd.args([
        "rust-generate",
        "--manifest-dir",
        &manifest_dir.to_string_lossy(),
        "--out-dir",
        &out_dir.to_string_lossy(),
        "--targets",
        targets,
    ]);
    if openapi {
        cmd.arg("--openapi");
    }
    if skip_java {
        cmd.arg("--skip-java");
    }
    if skip_native_copy {
        cmd.arg("--skip-native-copy");
    }
    if let Some(mr) = meta_route {
        cmd.args(["--meta-route", mr]);
    }
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("failed to invoke {}: {e}", cli.display()));
    assert!(
        status.success(),
        "flystem-codegen rust-generate failed with {status}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_defaults_when_no_config_present() {
        let dir = std::env::temp_dir().join("flystem_codegen_build_empty_test");
        let _ = std::fs::create_dir_all(&dir);
        let cfg = load_config(&dir);
        assert_eq!(cfg.effective_entity_dirs(), vec!["src".to_string()]);
        assert_eq!(cfg.out_dir, "src/crud");
        assert_eq!(cfg.targets, vec!["axum".to_string()]);
        assert!(!cfg.openapi);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
