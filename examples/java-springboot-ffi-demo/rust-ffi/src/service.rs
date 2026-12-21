use flystem_example_catalog::crud::book::service::{self as book_service, CreateDto};
use flystem_seaorm_core::UserId;
use flystem_seaorm_core::crud::CrudError;
use sea_orm::{DatabaseConnection, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Deserialize)]
pub struct BatchTxRequest {
    pub first_title: String,
    pub second_title: String,
    pub author: String,
    #[serde(default)]
    pub force_rollback: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchTxResult {
    pub committed: bool,
    pub rolled_back: bool,
    pub ids: Vec<Uuid>,
}

/// 批量创建图书并由 SeaORM 自主控制 JDBC 事务提交或回滚。
///
/// - `axum` 层直接薄转发到本方法，不写业务逻辑；
/// - 标注 `#[flystem_ffi]` 后由 `flystem-codegen` 自动生成 Rust FFI 派发与 Java `BookClient.batchTx(...)`。
#[flystem_seaorm_macros::flystem_ffi(entity = "book", perm = "demo:book:write")]
pub async fn batch_tx(
    db: &DatabaseConnection,
    req: BatchTxRequest,
    actor_id: Option<UserId>,
) -> Result<BatchTxResult, CrudError> {
    let tx = db.begin().await.map_err(CrudError::from)?;

    let first = match book_service::create(
        &tx,
        CreateDto {
            title: req.first_title,
            author: req.author.clone(),
            price: Some(10.0),
            enabled: Some(true),
        },
        actor_id.clone(),
    )
    .await
    {
        Ok(m) => m,
        Err(e) => {
            let _ = tx.rollback().await;
            return Err(e);
        }
    };

    let second = match book_service::create(
        &tx,
        CreateDto {
            title: req.second_title,
            author: req.author,
            price: Some(20.0),
            enabled: Some(true),
        },
        actor_id,
    )
    .await
    {
        Ok(m) => m,
        Err(e) => {
            let _ = tx.rollback().await;
            return Err(e);
        }
    };

    if req.force_rollback {
        let _ = tx.rollback().await;
        return Ok(BatchTxResult {
            committed: false,
            rolled_back: true,
            ids: Vec::new(),
        });
    }

    tx.commit().await.map_err(CrudError::from)?;
    Ok(BatchTxResult {
        committed: true,
        rolled_back: false,
        ids: vec![first.id, second.id],
    })
}
