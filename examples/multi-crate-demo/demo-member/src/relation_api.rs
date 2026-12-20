//! 跨 Crate 实体关联查询示例。
//!
//! 演示 `flystem-demo-member` 的 `borrow_record` 实体通过 SeaORM 2 `BelongsTo` 关联，
//! 直接 JOIN 联查 `flystem-demo-catalog` 中的 `book` 实体。

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use flystem_axum::auth::{AuthState, HasCrudState};
use flystem_axum::ApiError;
use flystem_example_catalog::entity::book;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::Serialize;
use uuid::Uuid;

use crate::entity::{borrow_record, member};

#[derive(Debug, Serialize)]
pub struct BorrowedBookItem {
    pub record: borrow_record::Model,
    pub book: Option<book::Model>,
}

#[derive(Debug, Serialize)]
pub struct MemberBorrowedBooks {
    pub member: member::Model,
    pub records: Vec<BorrowedBookItem>,
}

/// 跨 crate 关联查询路由（由 `FlystemApp::with_api_router` 挂载在 `route_prefix` 下）：
/// - `GET /member/{id}/borrowed-books`
pub fn router() -> Router<AuthState> {
    Router::new().route("/member/{id}/borrowed-books", get(handle_member_borrowed_books))
}

async fn handle_member_borrowed_books(
    State(state): State<AuthState>,
    Path(member_id): Path<Uuid>,
) -> Result<Json<MemberBorrowedBooks>, ApiError> {
    let db = state.crud_db();
    let member = crate::crud::member::service::get(&db, member_id).await?;

    // 跨 crate 关系联查：borrow_record (demo-member) -> book (demo-catalog)
    let pairs: Vec<(borrow_record::Model, Option<book::Model>)> = borrow_record::Entity::find()
        .filter(borrow_record::Column::MemberId.eq(member_id))
        .filter(borrow_record::Column::DeletedAt.eq(0))
        .find_also_related(book::Entity)
        .all(&db)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let records = pairs
        .into_iter()
        .map(|(record, book)| BorrowedBookItem { record, book })
        .collect();

    Ok(Json(MemberBorrowedBooks { member, records }))
}
