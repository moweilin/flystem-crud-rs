//! 统一文件存储模块（Local + S3 兼容对象存储 + `sys_files` / `sys_file_refs` 引用追踪 + 防竞态 GC）。

pub mod config;
pub mod crud {
    include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
}
pub mod entity;
pub mod refs;
pub mod service;

pub use config::{S3Config, StorageConfig};
pub use entity::{register_schema, sync_schema};
pub use refs::{extract_file_ids, FileRefOwner, FileRefTarget, RetentionPolicy};
pub use service::{FileQuery, GcReport, StorageError, StorageService, UploadInput};
