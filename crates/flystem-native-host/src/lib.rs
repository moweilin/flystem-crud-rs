//! 共享 Rust `dylib` 宿主运行时（全局唯一 `axum` + `tokio` + `sea-orm` + `flystem-ffi`）。
//!
//! 独立业务插件 `cdylib` 动态链接本库后：
//! - 整个 JVM 进程仅存在 **1 份** `axum` / `tokio` / `sea-orm` / `flystem-ffi` 代码段与 **1 个** Tokio Runtime；
//! - 插件内可直接使用原生 `axum::Router`、`tokio::spawn`、`tokio::time` 与 `flystem_ffi::runtime_handle()`；
//! - 启动期由 Java `FlystemFfiHostManager` 强制比对 `flystem_host_abi_fingerprint()` 与各插件导出的
//!   `flystem_module_abi_fingerprint()`，任何 `rustc` / `Cargo.lock` / `user-id-*` 不一致均 Fail-Fast 拦截。

use std::ffi::c_char;

include!(concat!(env!("OUT_DIR"), "/abi_fingerprint.rs"));

// 统一重导出公共底座依赖，确保插件与宿主共享同一份动态符号与全局静态状态
pub use axum;
pub use chrono;
pub use flystem_ffi;
pub use flystem_seaorm_core;
pub use sea_orm;
pub use serde;
pub use serde_json;
pub use tokio;
pub use uuid;

// 全局唯一的 Tokio Runtime C ABI 生命周期符号（由 Java FlystemFfiHostManager 仅初始化一次）
pub use flystem_ffi::{
    flystem_rt_active_threads, flystem_rt_init, flystem_rt_shutdown, free_c_string,
};

/// 导出宿主编译期 ABI 指纹（供 Java 加载插件时逐字节校验）。
#[unsafe(no_mangle)]
pub extern "C" fn flystem_host_abi_fingerprint() -> *const c_char {
    ABI_FINGERPRINT_NUL.as_ptr() as *const c_char
}

/// 供独立插件 `cdylib` 在根 `lib.rs` 中一行调用，导出插件编译期链接到的宿主 ABI 指纹。
#[macro_export]
macro_rules! export_module_abi {
    () => {
        #[unsafe(no_mangle)]
        pub extern "C" fn flystem_module_abi_fingerprint() -> *const ::std::ffi::c_char {
            $crate::ABI_FINGERPRINT_NUL.as_ptr() as *const ::std::ffi::c_char
        }
    };
}
