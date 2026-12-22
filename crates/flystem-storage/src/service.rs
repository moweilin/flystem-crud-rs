use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use chrono::{Duration as ChronoDuration, Utc};
use flystem_seaorm_core::crud::{next_version, not_deleted, paginate_select, PageSpec, PagedList};
use object_store::path::Path as ObjectPath;
use object_store::{ObjectStore, PutPayload};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait,
    DatabaseConnection, DatabaseTransaction, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tracing::{info, warn};
use uuid::Uuid;

use crate::config::StorageConfig;
use crate::entity::{file, file_ref};
use crate::refs::{FileRefOwner, FileRefTarget, RetentionPolicy};

/// 存储服务错误。
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("无效请求: {0}")]
    BadRequest(String),
    #[error("文件不存在: {0}")]
    NotFound(String),
    #[error("文件大小超出限制（最大 {0} 字节）")]
    TooLarge(usize),
    #[error("当前存储后端不支持该操作: {0}")]
    Unsupported(String),
    #[error("对象存储错误: {0}")]
    ObjectStore(String),
    #[error("数据库错误: {0}")]
    Db(#[from] sea_orm::DbErr),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
}

/// 文件上传入参。
#[derive(Debug, Clone)]
pub struct UploadInput {
    pub filename: String,
    pub content_type: String,
    pub data: Bytes,
    pub is_public: bool,
    pub retention: RetentionPolicy,
    /// 可选：上传时直接绑定到某个业务对象（不传则进入 `ref_count = 0` 宽限期）
    pub bind: Option<FileRefTarget>,
    pub actor_id: Option<Uuid>,
}

/// 文件分页查询过滤条件。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FileQuery {
    pub retention: Option<String>,
    pub unreferenced_only: Option<bool>,
    pub biz_type: Option<String>,
    pub biz_id: Option<String>,
    pub keyword: Option<String>,
}

/// GC 清理结果报告。
#[derive(Debug, Clone, Default, Serialize)]
pub struct GcReport {
    pub scanned: u64,
    pub deleted: u64,
    pub failed: u64,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn sanitize_ext(filename: &str) -> String {
    let ext = filename
        .rsplit('.')
        .next()
        .filter(|_| filename.contains('.'))
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect::<String>()
        .to_ascii_lowercase();
    if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    }
}

/// 统一文件存储服务（兼容本地磁盘与 S3 兼容对象存储 + 引用追踪 + 宽限期 GC）。
#[derive(Clone)]
pub struct StorageService {
    db: DatabaseConnection,
    store: Arc<dyn ObjectStore>,
    #[cfg(feature = "s3")]
    signer: Option<Arc<dyn object_store::signer::Signer>>,
    config: StorageConfig,
    bucket_label: String,
}

impl StorageService {
    /// 根据 [`StorageConfig`] 初始化本地或 S3 对象存储后端。
    pub fn from_config(db: DatabaseConnection, config: StorageConfig) -> Result<Self, StorageError> {
        let backend = config.backend.trim().to_ascii_lowercase();
        match backend.as_str() {
            "local" => {
                #[cfg(feature = "local")]
                {
                    std::fs::create_dir_all(&config.local_root)?;
                    let local = object_store::local::LocalFileSystem::new_with_prefix(
                        &config.local_root,
                    )
                    .map_err(|e| StorageError::ObjectStore(e.to_string()))?;
                    Ok(Self {
                        db,
                        store: Arc::new(local),
                        #[cfg(feature = "s3")]
                        signer: None,
                        config,
                        bucket_label: "local".to_string(),
                    })
                }
                #[cfg(not(feature = "local"))]
                {
                    Err(StorageError::Unsupported(
                        "未启用 flystem-storage 的 `local` feature".into(),
                    ))
                }
            }
            "s3" => {
                #[cfg(feature = "s3")]
                {
                    let s3 = &config.s3;
                    if s3.bucket.trim().is_empty() {
                        return Err(StorageError::BadRequest(
                            "storage.s3.bucket 不能为空".into(),
                        ));
                    }
                    let mut builder = object_store::aws::AmazonS3Builder::new()
                        .with_bucket_name(&s3.bucket)
                        .with_region(&s3.region)
                        .with_allow_http(s3.allow_http)
                        .with_virtual_hosted_style_request(s3.virtual_hosted_style);
                    if let Some(ref ep) = s3.endpoint {
                        if !ep.trim().is_empty() {
                            builder = builder.with_endpoint(ep);
                        }
                    }
                    if !s3.access_key_id.is_empty() {
                        builder = builder.with_access_key_id(&s3.access_key_id);
                    }
                    if !s3.secret_access_key.is_empty() {
                        builder = builder.with_secret_access_key(&s3.secret_access_key);
                    }
                    let client = Arc::new(
                        builder
                            .build()
                            .map_err(|e| StorageError::ObjectStore(e.to_string()))?,
                    );
                    let bucket_label = s3.bucket.clone();
                    Ok(Self {
                        db,
                        store: client.clone(),
                        signer: Some(client),
                        config,
                        bucket_label,
                    })
                }
                #[cfg(not(feature = "s3"))]
                {
                    Err(StorageError::Unsupported(
                        "未启用 flystem-storage 的 `s3` feature".into(),
                    ))
                }
            }
            other => Err(StorageError::BadRequest(format!(
                "不支持的存储后端 `{other}`，可选 `local` 或 `s3`"
            ))),
        }
    }

    pub fn config(&self) -> &StorageConfig {
        &self.config
    }

    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 上传文件到对象存储并写入 `sys_files`（若附带 `bind` 则同步写入 `sys_file_refs`）。
    pub async fn upload(&self, input: UploadInput) -> Result<file::Model, StorageError> {
        if input.data.is_empty() {
            return Err(StorageError::BadRequest("上传文件内容不能为空".into()));
        }
        if input.data.len() > self.config.max_file_size_bytes {
            return Err(StorageError::TooLarge(self.config.max_file_size_bytes));
        }

        let now = Utc::now();
        let file_id = Uuid::now_v7();
        let sha256 = sha256_hex(&input.data);
        let ext = sanitize_ext(&input.filename);
        let date_prefix = now.format("%Y/%m/%d");
        let raw_prefix = self.config.s3.key_prefix.trim_matches('/');
        let object_key = if self.config.backend.eq_ignore_ascii_case("s3") && !raw_prefix.is_empty()
        {
            format!("{raw_prefix}/{date_prefix}/{file_id}{ext}")
        } else {
            format!("{date_prefix}/{file_id}{ext}")
        };

        let obj_path = ObjectPath::from(object_key.as_str());
        let size_bytes = input.data.len() as i64;
        self.store
            .put(&obj_path, PutPayload::from_bytes(input.data))
            .await
            .map_err(|e| StorageError::ObjectStore(e.to_string()))?;

        let txn = self.db.begin().await?;
        let has_bind = input.bind.is_some();
        let model = file::ActiveModel {
            id: Set(file_id),
            storage_backend: Set(self.config.backend.to_ascii_lowercase()),
            bucket: Set(self.bucket_label.clone()),
            object_key: Set(object_key.clone()),
            original_name: Set(input.filename),
            content_type: Set(if input.content_type.trim().is_empty() {
                "application/octet-stream".to_string()
            } else {
                input.content_type
            }),
            size_bytes: Set(size_bytes),
            sha256: Set(sha256),
            is_public: Set(input.is_public),
            retention: Set(input.retention.as_str().to_string()),
            ref_count: Set(if has_bind { 1 } else { 0 }),
            unreferenced_at: Set(if has_bind { None } else { Some(now) }),
            deleted_at: Set(0),
            created_at: Set(now),
            created_by: Set(input.actor_id),
            updated_at: Set(now),
            updated_by: Set(input.actor_id),
            version: Set(1),
        };
        let inserted = match model.insert(&txn).await {
            Ok(m) => m,
            Err(e) => {
                // 数据库写失败时尝试回收刚写入的对象存储文件
                let _ = self.store.delete(&obj_path).await;
                return Err(StorageError::Db(e));
            }
        };

        if let Some(target) = input.bind {
            let r = file_ref::ActiveModel {
                id: Set(Uuid::now_v7()),
                file_id: Set(file_id),
                biz_type: Set(target.biz_type),
                biz_id: Set(target.biz_id),
                field_name: Set(target.field_name),
                created_at: Set(now),
                created_by: Set(input.actor_id),
            };
            r.insert(&txn).await?;
        }

        txn.commit().await?;
        Ok(inserted)
    }

    /// 获取未软删的文件元数据。
    pub async fn get_file(&self, file_id: Uuid) -> Result<file::Model, StorageError> {
        file::Entity::find_by_id(file_id)
            .filter(not_deleted(file::Column::DeletedAt))
            .one(&self.db)
            .await?
            .ok_or_else(|| StorageError::NotFound(file_id.to_string()))
    }

    /// 读取文件内容与元数据。
    pub async fn download(&self, file_id: Uuid) -> Result<(file::Model, Bytes), StorageError> {
        let meta = self.get_file(file_id).await?;
        let obj_path = ObjectPath::from(meta.object_key.as_str());
        let get_res = self
            .store
            .get(&obj_path)
            .await
            .map_err(|e| StorageError::ObjectStore(e.to_string()))?;
        let bytes = get_res
            .bytes()
            .await
            .map_err(|e| StorageError::ObjectStore(e.to_string()))?;
        Ok((meta, bytes))
    }

    /// 签发 S3 限时预签名下载 URL；本地后端若配置了 `public_base_url` 则拼接公开下载路径。
    pub async fn presign_get_url(
        &self,
        file_id: Uuid,
        ttl_secs: u64,
    ) -> Result<String, StorageError> {
        let meta = self.get_file(file_id).await?;
        #[cfg(feature = "s3")]
        if let Some(ref signer) = self.signer {
            let obj_path = ObjectPath::from(meta.object_key.as_str());
            let url = signer
                .signed_url(
                    http::Method::GET,
                    &obj_path,
                    Duration::from_secs(ttl_secs.clamp(30, 86_400)),
                )
                .await
                .map_err(|e| StorageError::ObjectStore(e.to_string()))?;
            return Ok(url.to_string());
        }
        let _ = ttl_secs;
        if let Some(ref base) = self.config.public_base_url {
            return Ok(format!(
                "{}/api/files/{}/download",
                base.trim_end_matches('/'),
                meta.id
            ));
        }
        Err(StorageError::Unsupported(
            "本地存储不支持 S3 预签名 URL，请直接访问 /api/files/{id}/download 或配置 storage.public_base_url".into(),
        ))
    }

    /// 分页查询文件列表。
    pub async fn list_files(
        &self,
        query: FileQuery,
        page: PageSpec,
    ) -> Result<PagedList<file::Model>, StorageError> {
        let mut select = file::Entity::find()
            .filter(not_deleted(file::Column::DeletedAt))
            .order_by_desc(file::Column::CreatedAt);

        if let Some(ref ret) = query.retention {
            if !ret.trim().is_empty() {
                select = select.filter(file::Column::Retention.eq(ret.trim()));
            }
        }
        if query.unreferenced_only == Some(true) {
            select = select.filter(file::Column::RefCount.eq(0));
        }
        if let Some(ref kw) = query.keyword {
            let kw = kw.trim();
            if !kw.is_empty() {
                select = select.filter(file::Column::OriginalName.contains(kw));
            }
        }
        if query.biz_type.is_some() || query.biz_id.is_some() {
            let mut ref_q = file_ref::Entity::find();
            if let Some(ref bt) = query.biz_type {
                ref_q = ref_q.filter(file_ref::Column::BizType.eq(bt));
            }
            if let Some(ref bid) = query.biz_id {
                ref_q = ref_q.filter(file_ref::Column::BizId.eq(bid));
            }
            let ids: Vec<Uuid> = ref_q
                .all(&self.db)
                .await?
                .into_iter()
                .map(|r| r.file_id)
                .collect();
            if ids.is_empty() {
                return Ok(PagedList {
                    items: Vec::new(),
                    total: 0,
                    page: page.normalized_page(),
                    page_size: page.limit(),
                    included: Default::default(),
                });
            }
            select = select.filter(file::Column::Id.is_in(ids));
        }

        Ok(paginate_select(select, &self.db, page).await?)
    }

    /// 切换文件保留策略（`auto_gc` / `permanent`）。
    pub async fn set_retention(
        &self,
        file_id: Uuid,
        retention: RetentionPolicy,
        actor_id: Option<Uuid>,
    ) -> Result<file::Model, StorageError> {
        let meta = self.get_file(file_id).await?;
        let next_ver = next_version(meta.version);
        let mut active: file::ActiveModel = meta.into();
        active.retention = Set(retention.as_str().to_string());
        active.updated_at = Set(Utc::now());
        active.updated_by = Set(actor_id);
        active.version = Set(next_ver);
        Ok(active.update(&self.db).await?)
    }

    /// 软删除文件（实际对象清理由 GC 宽限期后或显式清理完成）。
    pub async fn soft_delete(
        &self,
        file_id: Uuid,
        actor_id: Option<Uuid>,
    ) -> Result<(), StorageError> {
        let meta = self.get_file(file_id).await?;
        let now = Utc::now();
        let next_ver = next_version(meta.version);
        let mut active: file::ActiveModel = meta.into();
        active.deleted_at = Set(now.timestamp());
        active.updated_at = Set(now);
        active.updated_by = Set(actor_id);
        active.version = Set(next_ver);
        active.update(&self.db).await?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // 引用追踪（支持传入 &DatabaseConnection 或 &DatabaseTransaction 保证事务原子性）
    // -------------------------------------------------------------------------

    async fn refresh_file_ref_count<C: ConnectionTrait>(
        conn: &C,
        file_id: Uuid,
    ) -> Result<(), StorageError> {
        let Some(meta) = file::Entity::find_by_id(file_id).one(conn).await? else {
            return Ok(());
        };
        let count = file_ref::Entity::find()
            .filter(file_ref::Column::FileId.eq(file_id))
            .count(conn)
            .await? as i32;
        let now = Utc::now();
        let next_unreferenced = if count == 0 {
            meta.unreferenced_at.or(Some(now))
        } else {
            None
        };
        let next_ver = next_version(meta.version);
        let mut active: file::ActiveModel = meta.into();
        active.ref_count = Set(count);
        active.unreferenced_at = Set(next_unreferenced);
        active.updated_at = Set(now);
        active.version = Set(next_ver);
        active.update(conn).await?;
        Ok(())
    }

    /// 在指定连接/事务中幂等绑定单条文件引用。
    pub async fn bind_ref_with<C: ConnectionTrait>(
        &self,
        conn: &C,
        file_id: Uuid,
        target: &FileRefTarget,
        actor_id: Option<Uuid>,
    ) -> Result<(), StorageError> {
        // 校验文件存在且未软删，防止业务表写入死链
        let exists = file::Entity::find_by_id(file_id)
            .filter(not_deleted(file::Column::DeletedAt))
            .count(conn)
            .await?;
        if exists == 0 {
            return Err(StorageError::NotFound(file_id.to_string()));
        }

        let existing = file_ref::Entity::find()
            .filter(file_ref::Column::FileId.eq(file_id))
            .filter(file_ref::Column::BizType.eq(&target.biz_type))
            .filter(file_ref::Column::BizId.eq(&target.biz_id))
            .filter(file_ref::Column::FieldName.eq(&target.field_name))
            .one(conn)
            .await?;
        if existing.is_none() {
            let active = file_ref::ActiveModel {
                id: Set(Uuid::now_v7()),
                file_id: Set(file_id),
                biz_type: Set(target.biz_type.clone()),
                biz_id: Set(target.biz_id.clone()),
                field_name: Set(target.field_name.clone()),
                created_at: Set(Utc::now()),
                created_by: Set(actor_id),
            };
            active.insert(conn).await?;
        }
        Self::refresh_file_ref_count(conn, file_id).await
    }

    /// 在指定连接/事务中解除单条文件引用。
    pub async fn unbind_ref_with<C: ConnectionTrait>(
        &self,
        conn: &C,
        file_id: Uuid,
        target: &FileRefTarget,
    ) -> Result<(), StorageError> {
        file_ref::Entity::delete_many()
            .filter(file_ref::Column::FileId.eq(file_id))
            .filter(file_ref::Column::BizType.eq(&target.biz_type))
            .filter(file_ref::Column::BizId.eq(&target.biz_id))
            .filter(file_ref::Column::FieldName.eq(&target.field_name))
            .exec(conn)
            .await?;
        Self::refresh_file_ref_count(conn, file_id).await
    }

    /// 在指定连接/事务中按字段做集合 Diff 同步文件引用。
    pub async fn sync_refs_with<C: ConnectionTrait>(
        &self,
        conn: &C,
        biz_type: &str,
        biz_id: &str,
        field_name: &str,
        new_file_ids: &[Uuid],
        actor_id: Option<Uuid>,
    ) -> Result<(), StorageError> {
        let existing = file_ref::Entity::find()
            .filter(file_ref::Column::BizType.eq(biz_type))
            .filter(file_ref::Column::BizId.eq(biz_id))
            .filter(file_ref::Column::FieldName.eq(field_name))
            .all(conn)
            .await?;

        let old_set: BTreeSet<Uuid> = existing.iter().map(|r| r.file_id).collect();
        let new_set: BTreeSet<Uuid> = new_file_ids.iter().copied().collect();
        let target = FileRefTarget::new(biz_type, biz_id, field_name);

        for &fid in new_set.difference(&old_set) {
            self.bind_ref_with(conn, fid, &target, actor_id).await?;
        }
        for &fid in old_set.difference(&new_set) {
            self.unbind_ref_with(conn, fid, &target).await?;
        }
        Ok(())
    }

    /// 在指定连接/事务中一次性解除某业务记录名下的全部文件引用。
    pub async fn unbind_all_for_biz_with<C: ConnectionTrait>(
        &self,
        conn: &C,
        biz_type: &str,
        biz_id: &str,
    ) -> Result<(), StorageError> {
        let existing = file_ref::Entity::find()
            .filter(file_ref::Column::BizType.eq(biz_type))
            .filter(file_ref::Column::BizId.eq(biz_id))
            .all(conn)
            .await?;
        if existing.is_empty() {
            return Ok(());
        }
        let affected_ids: BTreeSet<Uuid> = existing.iter().map(|r| r.file_id).collect();
        file_ref::Entity::delete_many()
            .filter(file_ref::Column::BizType.eq(biz_type))
            .filter(file_ref::Column::BizId.eq(biz_id))
            .exec(conn)
            .await?;
        for fid in affected_ids {
            Self::refresh_file_ref_count(conn, fid).await?;
        }
        Ok(())
    }

    /// 根据 [`FileRefOwner`] 声明做全字段集合 Diff（同时适用于新建与修改）。
    pub async fn sync_owner<C: ConnectionTrait, T: FileRefOwner>(
        &self,
        conn: &C,
        owner: &T,
        actor_id: Option<Uuid>,
    ) -> Result<(), StorageError> {
        let biz_id = owner.biz_id();
        let existing = file_ref::Entity::find()
            .filter(file_ref::Column::BizType.eq(T::BIZ_TYPE))
            .filter(file_ref::Column::BizId.eq(&biz_id))
            .all(conn)
            .await?;

        let old_pairs: BTreeSet<(String, Uuid)> = existing
            .iter()
            .map(|r| (r.field_name.clone(), r.file_id))
            .collect();

        let mut new_pairs: BTreeSet<(String, Uuid)> = BTreeSet::new();
        for (field, ids) in owner.file_refs() {
            for id in ids {
                new_pairs.insert((field.to_string(), id));
            }
        }

        for (field, fid) in new_pairs.difference(&old_pairs) {
            let target = FileRefTarget::new(T::BIZ_TYPE, &biz_id, field);
            self.bind_ref_with(conn, *fid, &target, actor_id).await?;
        }
        for (field, fid) in old_pairs.difference(&new_pairs) {
            let target = FileRefTarget::new(T::BIZ_TYPE, &biz_id, field);
            self.unbind_ref_with(conn, *fid, &target).await?;
        }
        Ok(())
    }

    /// 根据 [`FileRefOwner`] 一键释放该实体名下全部文件引用。
    pub async fn release_owner<C: ConnectionTrait, T: FileRefOwner>(
        &self,
        conn: &C,
        owner: &T,
    ) -> Result<(), StorageError> {
        self.unbind_all_for_biz_with(conn, T::BIZ_TYPE, &owner.biz_id())
            .await
    }

    /// 托管事务高层 API（新建 / 修改统一写法）：
    /// 自动开启事务 → 执行业务写库闭包并返回完整实体 → 自动 `sync_owner` 同步引用 → 提交（任一步失败自动整事务回滚）。
    pub async fn save_with_refs<T, E, F>(
        &self,
        actor_id: Option<Uuid>,
        op: F,
    ) -> Result<T, E>
    where
        T: FileRefOwner,
        E: From<StorageError> + From<sea_orm::DbErr>,
        F: for<'a> FnOnce(&'a DatabaseTransaction) -> Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>,
    {
        let txn = self.db.begin().await?;
        let saved = op(&txn).await?;
        self.sync_owner(&txn, &saved, actor_id).await?;
        txn.commit().await?;
        Ok(saved)
    }

    /// 托管事务高层 API（删除）：
    /// 自动开启事务 → 执行业务删除闭包 → 自动 `release_owner` 释放全部引用 → 提交。
    pub async fn delete_with_refs<T, E, F>(&self, owner: &T, op: F) -> Result<(), E>
    where
        T: FileRefOwner,
        E: From<StorageError> + From<sea_orm::DbErr>,
        F: for<'a> FnOnce(&'a DatabaseTransaction) -> Pin<Box<dyn Future<Output = Result<(), E>> + Send + 'a>>,
    {
        let txn = self.db.begin().await?;
        op(&txn).await?;
        self.release_owner(&txn, owner).await?;
        txn.commit().await?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // 防竞态未引用文件 GC
    // -------------------------------------------------------------------------

    /// 清理超过宽限期且 `retention = "auto_gc"` 的未引用文件与已软删文件。
    ///
    /// 防竞态策略：先在数据库层用条件更新抢占（确认 `ref_count = 0 AND retention = 'auto_gc'`），
    /// 抢占成功后再删除底层对象存储文件并物理删除数据库行，避免宽限期边界并发误删。
    pub async fn gc_unreferenced(
        &self,
        grace_secs: i64,
        batch_size: u64,
    ) -> Result<GcReport, StorageError> {
        let now = Utc::now();
        let cutoff = now - ChronoDuration::seconds(grace_secs.max(0));
        let cutoff_ts = cutoff.timestamp();

        let candidates = file::Entity::find()
            .filter(file::Column::Retention.eq(RetentionPolicy::AutoGc.as_str()))
            .filter(
                Condition::any()
                    .add(
                        Condition::all()
                            .add(file::Column::DeletedAt.eq(0_i64))
                            .add(file::Column::RefCount.eq(0))
                            .add(file::Column::UnreferencedAt.lte(cutoff)),
                    )
                    .add(
                        Condition::all()
                            .add(file::Column::DeletedAt.gt(0_i64))
                            .add(file::Column::DeletedAt.lte(cutoff_ts)),
                    ),
            )
            .limit(batch_size.clamp(1, 1000))
            .all(&self.db)
            .await?;

        let mut report = GcReport {
            scanned: candidates.len() as u64,
            deleted: 0,
            failed: 0,
        };

        for item in candidates {
            // 若尚未软删，先条件抢占：确保此刻 ref_count 仍为 0 且仍为 auto_gc
            if item.deleted_at == 0 {
                let claim = file::Entity::update_many()
                    .col_expr(file::Column::DeletedAt, Expr::value(now.timestamp()))
                    .filter(file::Column::Id.eq(item.id))
                    .filter(file::Column::Retention.eq(RetentionPolicy::AutoGc.as_str()))
                    .filter(file::Column::RefCount.eq(0))
                    .filter(file::Column::DeletedAt.eq(0_i64))
                    .exec(&self.db)
                    .await?;
                if claim.rows_affected == 0 {
                    continue;
                }
            }

            let obj_path = ObjectPath::from(item.object_key.as_str());
            match self.store.delete(&obj_path).await {
                Ok(()) | Err(object_store::Error::NotFound { .. }) => {
                    if let Err(err) = file::Entity::delete_by_id(item.id).exec(&self.db).await {
                        warn!(file_id = %item.id, error = %err, "Failed to delete file record after object removal");
                        report.failed += 1;
                    } else {
                        report.deleted += 1;
                    }
                }
                Err(err) => {
                    warn!(file_id = %item.id, key = %item.object_key, error = %err, "GC failed to delete object");
                    report.failed += 1;
                }
            }
        }

        Ok(report)
    }

    /// 按 `StorageConfig` 启动后台定时 GC 任务（`gc_enabled = false` 时不启动）。
    pub fn spawn_gc_task(&self) -> Option<tokio::task::JoinHandle<()>> {
        if !self.config.gc_enabled {
            return None;
        }
        let svc = self.clone();
        let interval_secs = self.config.gc_interval_secs.max(60);
        let grace_secs = self.config.orphan_grace_secs;
        let batch_size = self.config.gc_batch_size;
        Some(tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
            ticker.tick().await; // 跳过启动瞬间首次 tick
            loop {
                ticker.tick().await;
                match svc.gc_unreferenced(grace_secs, batch_size).await {
                    Ok(rep) if rep.deleted > 0 || rep.failed > 0 => {
                        info!(
                            scanned = rep.scanned,
                            deleted = rep.deleted,
                            failed = rep.failed,
                            "Storage GC cycle completed"
                        );
                    }
                    Err(err) => warn!(error = %err, "Storage GC cycle failed"),
                    _ => {}
                }
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::{Database, DbBackend, Schema};

    #[test]
    fn storage_entities_generate_valid_multi_db_ddl() {
        for backend in [DbBackend::Postgres, DbBackend::Sqlite, DbBackend::MySql] {
            let schema = Schema::new(backend);
            let f_sql = backend
                .build(&schema.create_table_from_entity(file::Entity))
                .to_string();
            let r_sql = backend
                .build(&schema.create_table_from_entity(file_ref::Entity))
                .to_string();
            assert!(f_sql.contains("CURRENT_TIMESTAMP"), "{backend:?}: {f_sql}");
            assert!(
                r_sql.contains("FOREIGN KEY") && r_sql.contains("ON DELETE CASCADE"),
                "{backend:?}: {r_sql}"
            );
        }
    }

    struct DummyNotice {
        id: Uuid,
        cover: Option<Uuid>,
        attachments: Vec<Uuid>,
    }

    impl FileRefOwner for DummyNotice {
        const BIZ_TYPE: &'static str = "notice";
        fn biz_id(&self) -> String {
            self.id.to_string()
        }
        fn file_refs(&self) -> Vec<(&'static str, Vec<Uuid>)> {
            vec![
                ("cover", self.cover.into_iter().collect()),
                ("attachments", self.attachments.clone()),
            ]
        }
    }

    #[cfg(all(feature = "local", feature = "sqlite"))]
    #[tokio::test]
    async fn local_upload_ref_tracking_rollback_and_gc_lifecycle() {
        let tmp_dir = std::env::temp_dir().join(format!("flystem_storage_test_{}", Uuid::now_v7()));
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::sync_schema(&db).await.unwrap();

        let cfg = StorageConfig {
            backend: "local".into(),
            local_root: tmp_dir.clone(),
            ..StorageConfig::default()
        };
        let svc = StorageService::from_config(db, cfg).unwrap();

        // 1. 上传 3 个文件：A(auto_gc)、B(auto_gc)、C(permanent)
        let f_a = svc
            .upload(UploadInput {
                filename: "a.txt".into(),
                content_type: "text/plain".into(),
                data: Bytes::from_static(b"hello-a"),
                is_public: false,
                retention: RetentionPolicy::AutoGc,
                bind: None,
                actor_id: None,
            })
            .await
            .unwrap();
        let f_b = svc
            .upload(UploadInput {
                filename: "b.txt".into(),
                content_type: "text/plain".into(),
                data: Bytes::from_static(b"hello-b"),
                is_public: true,
                retention: RetentionPolicy::AutoGc,
                bind: None,
                actor_id: None,
            })
            .await
            .unwrap();
        let f_c = svc
            .upload(UploadInput {
                filename: "c.txt".into(),
                content_type: "text/plain".into(),
                data: Bytes::from_static(b"hello-c"),
                is_public: true,
                retention: RetentionPolicy::Permanent,
                bind: None,
                actor_id: None,
            })
            .await
            .unwrap();

        assert_eq!(f_a.ref_count, 0);
        assert!(f_a.unreferenced_at.is_some());

        // 2. 创建业务记录绑定 A
        let notice_id = Uuid::now_v7();
        let created = svc
            .save_with_refs::<_, StorageError, _>(None, |_txn| {
                Box::pin(async move {
                    Ok(DummyNotice {
                        id: notice_id,
                        cover: Some(f_a.id),
                        attachments: vec![],
                    })
                })
            })
            .await
            .unwrap();
        assert_eq!(svc.get_file(f_a.id).await.unwrap().ref_count, 1);
        assert!(svc.get_file(f_a.id).await.unwrap().unreferenced_at.is_none());

        // 3. 模拟修改失败（传入不存在的文件 ID），整个事务应回滚，A 引用完好
        let missing_id = Uuid::now_v7();
        let fail_res = svc
            .save_with_refs::<_, StorageError, _>(None, |_txn| {
                Box::pin(async move {
                    Ok(DummyNotice {
                        id: notice_id,
                        cover: Some(missing_id),
                        attachments: vec![],
                    })
                })
            })
            .await;
        assert!(fail_res.is_err());
        assert_eq!(svc.get_file(f_a.id).await.unwrap().ref_count, 1);

        // 4. 修改业务记录：cover 从 A 换为 B -> A 归零，B 变 1
        let updated = svc
            .save_with_refs::<_, StorageError, _>(None, |_txn| {
                Box::pin(async move {
                    Ok(DummyNotice {
                        id: created.id,
                        cover: Some(f_b.id),
                        attachments: vec![],
                    })
                })
            })
            .await
            .unwrap();
        assert_eq!(svc.get_file(f_a.id).await.unwrap().ref_count, 0);
        assert_eq!(svc.get_file(f_b.id).await.unwrap().ref_count, 1);

        // 5. 运行 GC（grace_secs = 0）：应清理 A，保留 B（有引用）和 C（permanent）
        let rep = svc.gc_unreferenced(0, 50).await.unwrap();
        assert_eq!(rep.deleted, 1);
        assert!(svc.get_file(f_a.id).await.is_err());
        assert!(svc.get_file(f_b.id).await.is_ok());
        assert!(svc.get_file(f_c.id).await.is_ok());

        // 6. 删除业务记录释放 B
        svc.delete_with_refs::<_, StorageError, _>(&updated, |_txn| Box::pin(async { Ok(()) }))
            .await
            .unwrap();
        assert_eq!(svc.get_file(f_b.id).await.unwrap().ref_count, 0);

        let (_, bytes) = svc.download(f_c.id).await.unwrap();
        assert_eq!(bytes.as_ref(), b"hello-c");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
