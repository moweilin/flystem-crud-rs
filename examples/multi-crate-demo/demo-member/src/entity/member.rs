use sea_orm::entity::prelude::*;

/// 会员域实体：会员（位于独立 crate `flystem-demo-member`）。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "member", display_name = "会员")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, utoipa::ToSchema)]
#[sea_orm(table_name = "mc_members")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub nickname: String,
    pub email: Option<String>,
    #[sea_orm(default_value = 0)]
    pub points: i32,
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
