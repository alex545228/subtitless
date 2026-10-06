use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "user_subscriptions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: Uuid,
    pub user_id: Uuid,
    pub tier_name: String,
    pub started_at: DateTimeUtc,
    pub expires_at: DateTimeUtc,
    pub auto_renew: bool,
    pub mother_invoice_id: Option<i32>,
    pub granted_tokens: Decimal,
    pub status: String,
    pub retry_count: i32,
    pub retry_at: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
