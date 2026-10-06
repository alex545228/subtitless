use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "tier_limits")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: Uuid,
    pub tier_name: String,
    pub priority: i32,
    pub max_resolution_height: i32,
    pub max_fps: i32,
    pub max_duration_seconds: i32,
    pub default_tokens: Decimal,
    pub max_storage_bytes: i64,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
