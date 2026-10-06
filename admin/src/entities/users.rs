use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "users")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: Uuid,
    pub email: String,
    pub password_hash: String,
    pub username: String,
    pub tier_name: String,
    pub priority: i32,
    pub videos_processed_current_month: i32,
    pub storage_used_bytes: i64,
    pub tokens_balance: Decimal,
    pub is_admin: bool,
    pub admin_since: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
    pub refresh_token: Option<String>,
    pub refresh_token_expires_at: Option<DateTimeUtc>,
    pub is_banned: bool,
    pub ban_reason: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
