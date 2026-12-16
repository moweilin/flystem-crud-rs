use sea_orm::entity::prelude::*;

/// 用户公告已读记录（复合主键 `notice_id + user_id`）。
#[flystem_seaorm_macros::entity(extends(AppendEntity), prefix_env = "FLYSTEM_SYS_TABLE_PREFIX")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "notice_reads")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub notice_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: Uuid,
    #[sea_orm(default_expr = "Expr::current_timestamp()")]
    pub read_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "notice_id", to = "id", on_delete = "Cascade")]
    pub notice: BelongsTo<super::notice::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
