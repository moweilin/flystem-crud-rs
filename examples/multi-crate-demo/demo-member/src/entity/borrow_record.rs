use sea_orm::entity::prelude::*;

/// 借阅记录实体：同时演示同 crate（`member`）与跨 crate（`flystem_example_catalog::entity::book`）关联关系。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "borrow_record", display_name = "借阅记录")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, utoipa::ToSchema)]
#[sea_orm(table_name = "mc_borrow_records")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 所属会员 ID（同 crate 外键 → `mc_members.id`）
    #[sea_orm(indexed)]
    pub member_id: Uuid,
    /// 所借图书 ID（跨 crate 外键 → `flystem-example-catalog::demo_books.id`）
    #[sea_orm(indexed)]
    pub book_id: Uuid,
    #[sea_orm(default_value = "borrowed")]
    pub status: String,
    pub note: Option<String>,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
    /// 同 crate 关联：所属会员
    #[sea_orm(belongs_to, from = "member_id", to = "id", on_delete = "Cascade")]
    pub member: BelongsTo<super::member::Entity>,
    /// 跨 crate 关联：所借图书（引用共享库 `flystem_example_catalog` 实体）
    #[sea_orm(belongs_to, from = "book_id", to = "id", on_delete = "Restrict")]
    pub book: BelongsTo<flystem_example_catalog::entity::book::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
