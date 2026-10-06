use sea_orm::entity::prelude::*;

// NOTE: This entity is named admin_actions in codebase,
// but maps to the actual table admin_action_logs (migration 004).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "admin_action_logs")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: Uuid,
    pub admin_id: Uuid,
    pub action_type: String,
    pub target_user_id: Option<Uuid>,
    pub target_resource_type: Option<String>,
    pub target_resource_id: Option<Uuid>,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub details: Option<Json>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub created_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
