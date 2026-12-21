use sea_orm::entity::prelude::*;

/// 文件元数据实体：记录对象存储位置、SHA-256、保留策略与引用生命周期状态。
#[flystem_seaorm_macros::entity(extends(BaseEntity), prefix_env = "FLYSTEM_STORAGE_TABLE_PREFIX")]
#[flystem_crud(domain = "storage_file", display_name = "文件", route = "/storage/files", perm = "sys:file")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "files")]
pub struct Model {
    /// 主键（UUIDv7）
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 存储后端标识：`local` / `s3`
    pub storage_backend: String,
    /// 存储桶名（本地模式为 `"local"`）
    #[sea_orm(default_value = "local")]
    pub bucket: String,
    /// 对象存储路径键（全局唯一）
    #[sea_orm(unique)]
    pub object_key: String,
    /// 原始文件名
    pub original_name: String,
    /// MIME 类型
    #[sea_orm(default_value = "application/octet-stream")]
    pub content_type: String,
    /// 文件字节大小
    pub size_bytes: i64,
    /// 内容 SHA-256 hex（带索引，用于校验/去重）
    #[sea_orm(indexed)]
    pub sha256: String,
    /// 是否允许匿名公开下载
    #[sea_orm(default_value = false)]
    pub is_public: bool,
    /// 保留策略：`auto_gc`（允许自动清理）| `permanent`（永久保留，GC 绝对跳过）
    #[sea_orm(indexed, default_value = "auto_gc")]
    pub retention: String,
    /// 当前有效业务引用计数（由事务内 `COUNT(*)` 精确维护）
    #[sea_orm(indexed, default_value = 0)]
    pub ref_count: i32,
    /// 引用归零时间（有引用时为 `None`；归零或初始未绑定上传时为 `Some(now)`）
    #[sea_orm(indexed)]
    pub unreferenced_at: Option<DateTimeUtc>,
    /// 软删除时间戳（0=未删）
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
    /// 关联的业务引用记录
    #[sea_orm(has_many)]
    pub refs: HasMany<super::file_ref::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
