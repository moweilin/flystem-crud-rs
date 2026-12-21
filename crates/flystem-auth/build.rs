//! 为 auth 实体表名提供编译期前缀默认值：env 键 `ENV_KEY`，未设时默认 `DEFAULT_PREFIX`（非空）。
//! 通过 `cargo:rustc-env` 注入，使宏内 `env!($env_name)` 恒有值，供 `concat!` 编译期拼接表名。
//! 构建环境设该 env 可覆盖默认；变更触发重编。
//!
//! 注：`#[flystem_seaorm_macros::table_prefix(env = "FLYSTEM_AUTH_TABLE_PREFIX")]` 传入的键名
//! 须与此处 `ENV_KEY` 一致（默认值的单一来源在本文件）。

/// 前缀 env 键名（默认值来源；须与实体宏调用传入的键名一致）
const ENV_KEY: &str = "FLYSTEM_AUTH_TABLE_PREFIX";
/// 未设 env 时的默认前缀（非空）
const DEFAULT_PREFIX: &str = "sys_";

fn main() {
    let prefix = std::env::var(ENV_KEY).unwrap_or_else(|_| DEFAULT_PREFIX.to_string());
    println!("cargo:rustc-env={ENV_KEY}={prefix}");
    println!("cargo:rerun-if-env-changed={ENV_KEY}");
    flystem_codegen_build::run();
}
