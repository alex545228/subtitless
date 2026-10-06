use actix_web::{web, HttpResponse, HttpRequest, HttpMessage, Result};
use sea_orm::{DatabaseConnection, Statement, ConnectionTrait};
use uuid::Uuid;
use tracing::{info, error};
use serde_json::json;

use crate::models::{
    Claims, ErrorResponse, ChangePriorityRequest, GrantAdminRequest,
    ChangePasswordRequest, AdminUserListResponse,
};
use crate::utils::password;

// GET /admin-api/me - Get current admin user info
pub async fn get_current_admin(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let user_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| {
            error!("Failed to parse user ID from claims: {}", e);
            return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid user ID"));
        })
        .unwrap();

    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT id, email, username, tier_name::text as tier_name, tokens_balance, is_admin, created_at
        FROM users
        WHERE id = $1
        "#,
        vec![user_id.into()],
    )).await;

    match result {
        Ok(Some(row)) => {
            let user = json!({
                "id": row.try_get::<Uuid>("", "id").ok(),
                "email": row.try_get::<String>("", "email").ok(),
                "username": row.try_get::<String>("", "username").ok(),
                "tier_name": row.try_get::<String>("", "tier_name").ok(),
                "tokens_balance": row.try_get::<i32>("", "tokens_balance").ok(),
                "is_admin": row.try_get::<bool>("", "is_admin").ok(),
                "created_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").ok(),
            });
            HttpResponse::Ok().json(user)
        }
        Ok(None) => HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to get current admin: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"))
        }
    }
}

// Helper function to log admin actions
async fn log_admin_action(
    db: &DatabaseConnection,
    admin_id: Uuid,
    action_type: &str,
    target_user_id: Option<Uuid>,
    old_value: Option<String>,
    new_value: Option<String>,
    details: Option<serde_json::Value>,
    ip: Option<String>,
    user_agent: Option<String>,
) -> Result<(), String> {
    let query = Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        INSERT INTO admin_action_logs 
        (admin_id, action_type, target_user_id, old_value, new_value, details, ip_address, user_agent)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        "#,
        vec![
            admin_id.into(),
            action_type.into(),
            target_user_id.into(),
            old_value.into(),
            new_value.into(),
            details.into(),
            ip.into(),
            user_agent.into(),
        ],
    );

    db.execute(query)
        .await
        .map_err(|e| format!("Failed to log admin action: {}", e))?;

    Ok(())
}

// GET /api/admin/users - List all users (admin only)
pub async fn list_users(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    query: web::Query<std::collections::HashMap<String, String>>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    // Optional filters
    let tier_filter = query.get("tier");
    let is_admin_filter = query.get("is_admin");
    let limit: i64 = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(100);
    let offset: i64 = query.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);

    // Build WHERE clause for both queries
    let mut where_clause = String::from(" WHERE 1=1");
    let mut count_values: Vec<sea_orm::Value> = vec![];
    let mut param_idx = 1;

    if let Some(tier) = tier_filter {
        where_clause.push_str(&format!(" AND tier_name = ${}", param_idx));
        count_values.push(tier.to_string().into());
        param_idx += 1;
    }

    if let Some(admin_str) = is_admin_filter {
        if let Ok(is_admin) = admin_str.parse::<bool>() {
            where_clause.push_str(&format!(" AND is_admin = ${}", param_idx));
            count_values.push(is_admin.into());
            param_idx += 1;
        }
    }

    let utm_channel_filter = query.get("utm_channel");
    if let Some(ch) = utm_channel_filter {
        where_clause.push_str(&format!(" AND utm_channel = ${}", param_idx));
        count_values.push(ch.to_string().into());
        param_idx += 1;
    }

    // Get total count with filters
    let count_sql = format!("SELECT COUNT(*) as count FROM users{}", where_clause);
    let count_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        &count_sql,
        count_values.clone(),
    )).await;

    let total_count: i64 = match count_result {
        Ok(Some(row)) => row.try_get("", "count").unwrap_or(0),
        _ => 0,
    };

    let mut sql = format!(
        r#"
        SELECT 
            id, username, email, tier_name::text as tier_name, priority, 
            is_admin, admin_since, tokens_balance::text as tokens_balance, 
            videos_processed_current_month, storage_used_bytes,
            created_at, last_login_at, registration_ip, last_login_ip,
            utm_source, utm_channel
        FROM users
        {}
        "#,
        where_clause
    );

    sql.push_str(&format!(" ORDER BY created_at DESC LIMIT ${} OFFSET ${}", param_idx, param_idx + 1));
    count_values.push(limit.into());
    count_values.push(offset.into());

    let result = db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        &sql,
        count_values,
    )).await;

    match result {
        Ok(rows) => {
            info!("Fetched {} users from database", rows.len());
            let users: Vec<AdminUserListResponse> = rows.iter().filter_map(|row| {
                let user = AdminUserListResponse {
                    id: match row.try_get("", "id") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse id: {}", e);
                            return None;
                        }
                    },
                    username: match row.try_get("", "username") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse username: {}", e);
                            return None;
                        }
                    },
                    email: match row.try_get("", "email") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse email: {}", e);
                            return None;
                        }
                    },
                    tier_name: match row.try_get("", "tier_name") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse tier_name: {}", e);
                            return None;
                        }
                    },
                    priority: match row.try_get("", "priority") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse priority: {}", e);
                            return None;
                        }
                    },
                    is_admin: match row.try_get("", "is_admin") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse is_admin: {}", e);
                            return None;
                        }
                    },
                    admin_since: row.try_get("", "admin_since").ok(),
                    tokens_balance: match row.try_get::<String>("", "tokens_balance") {
                        Ok(v) => v.parse().unwrap_or(0.0),
                        Err(e) => {
                            error!("Failed to parse tokens_balance: {}", e);
                            return None;
                        }
                    },
                    videos_processed_current_month: match row.try_get("", "videos_processed_current_month") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse videos_processed_current_month: {}", e);
                            return None;
                        }
                    },
                    storage_used_bytes: match row.try_get("", "storage_used_bytes") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse storage_used_bytes: {}", e);
                            return None;
                        }
                    },
                    created_at: match row.try_get("", "created_at") {
                        Ok(v) => v,
                        Err(e) => {
                            error!("Failed to parse created_at: {}", e);
                            return None;
                        }
                    },
                    last_login_at: row.try_get("", "last_login_at").ok(),
                    registration_ip: row.try_get("", "registration_ip").ok().flatten(),
                    last_login_ip: row.try_get("", "last_login_ip").ok().flatten(),
                    utm_source: row.try_get("", "utm_source").ok().flatten(),
                    utm_channel: row.try_get("", "utm_channel").ok().flatten(),
                };
                Some(user)
            }).collect();

            info!("Successfully parsed {} users", users.len());

            HttpResponse::Ok().json(serde_json::json!({
                "users": users,
                "total": total_count
            }))
        }
        Err(e) => {
            error!("Failed to fetch users: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to fetch users"))
        }
    }
}

// POST /api/admin/users/{id}/priority - Change user priority (admin only)
pub async fn change_user_priority(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
    body: web::Json<ChangePriorityRequest>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = path.into_inner();
    let new_priority = body.priority;

    // Validate priority range
    if new_priority < 1 || new_priority > 10 {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Priority must be between 1 and 10"));
    }

    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Get current priority
    let current_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT priority, tier_name::text as tier_name FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    let (old_priority, tier_name) = match current_result {
        Ok(Some(row)) => {
            let priority: i32 = row.try_get("", "priority").unwrap();
            let tier: String = row.try_get("", "tier_name").unwrap();
            (priority, tier)
        }
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to fetch user: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    // Find the tier that matches the new priority (exact match first, then closest with lower priority value)
    let tier_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT tier_name 
        FROM tier_limits 
        WHERE priority <= $1
        ORDER BY priority DESC
        LIMIT 1
        "#,
        vec![new_priority.into()],
    )).await;

    let new_tier_name: String = match tier_result {
        Ok(Some(row)) => row.try_get("", "tier_name").unwrap_or_else(|_| "free".to_string()),
        _ => {
            // Fallback: determine tier based on priority ranges
            match new_priority {
                1 => "premium".to_string(),
                2..=4 => "business".to_string(),
                5..=7 => "economy".to_string(),
                _ => "free".to_string(),
            }
        }
    };

    // Update priority and tier_name together
    let update_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE users SET priority = $1, tier_name = $2 WHERE id = $3",
        vec![new_priority.into(), new_tier_name.clone().into(), target_user_id.into()],
    )).await;

    if let Err(e) = update_result {
        error!("Failed to update priority: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to update priority"));
    }

    // Log the action
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let details = serde_json::json!({
        "reason": body.reason,
        "old_tier_name": tier_name,
        "new_tier_name": new_tier_name,
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "CHANGE_PRIORITY",
        Some(target_user_id),
        Some(old_priority.to_string()),
        Some(new_priority.to_string()),
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    info!("Admin {} changed priority for user {} from {} to {} (tier: {} -> {})", 
          admin_id, target_user_id, old_priority, new_priority, tier_name, new_tier_name);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "Priority updated successfully",
        "old_priority": old_priority,
        "new_priority": new_priority,
        "old_tier_name": tier_name,
        "new_tier_name": new_tier_name
    }))
}

// POST /api/admin/users/{id}/grant-admin - Grant admin rights (admin only)
pub async fn grant_admin_rights(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
    body: Option<web::Json<GrantAdminRequest>>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = path.into_inner();
    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Check if user already admin
    let check_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT is_admin FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    match check_result {
        Ok(Some(row)) => {
            let is_admin: bool = row.try_get("", "is_admin").unwrap();
            if is_admin {
                return HttpResponse::BadRequest().json(ErrorResponse::new("User is already an admin"));
            }
        }
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to check user: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    // Grant admin rights (trigger will set admin_since automatically)
    let update_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE users SET is_admin = TRUE WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    if let Err(e) = update_result {
        error!("Failed to grant admin rights: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to grant admin rights"));
    }

    // Log the action
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let details = serde_json::json!({
        "reason": body.as_ref().and_then(|b| b.reason.clone()),
        "granted_by": claims.username.as_deref().unwrap_or("unknown"),
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "GRANT_ADMIN",
        Some(target_user_id),
        Some("false".to_string()),
        Some("true".to_string()),
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    info!("Admin {} granted admin rights to user {}", admin_id, target_user_id);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "Admin rights granted successfully"
    }))
}

// POST /api/admin/users/{id}/revoke-admin - Revoke admin rights (admin only)
pub async fn revoke_admin_rights(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
    body: Option<web::Json<GrantAdminRequest>>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = path.into_inner();
    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Prevent self-revocation
    if admin_id == target_user_id {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Cannot revoke your own admin rights"));
    }

    // Revoke admin rights (trigger will clear admin_since automatically)
    let update_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE users SET is_admin = FALSE WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    if let Err(e) = update_result {
        error!("Failed to revoke admin rights: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to revoke admin rights"));
    }

    // Log the action
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let details = serde_json::json!({
        "reason": body.as_ref().and_then(|b| b.reason.clone()),
        "revoked_by": claims.username.as_deref().unwrap_or("unknown"),
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "REVOKE_ADMIN",
        Some(target_user_id),
        Some("true".to_string()),
        Some("false".to_string()),
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    info!("Admin {} revoked admin rights from user {}", admin_id, target_user_id);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "Admin rights revoked successfully"
    }))
}

// GET /api/admin/logs - Get admin action logs (admin only)
pub async fn get_admin_logs(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    query: web::Query<std::collections::HashMap<String, String>>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let limit: i64 = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
    let offset: i64 = query.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
    let action_type_filter = query.get("action_type");

    // Build WHERE clause for reuse in both count and data queries
    let mut where_clause = String::from(" WHERE 1=1");
    let mut filter_values: Vec<sea_orm::Value> = vec![];
    let mut param_idx = 1;

    if let Some(action_type) = action_type_filter {
        where_clause.push_str(&format!(" AND l.action_type = ${}", param_idx));
        filter_values.push(action_type.to_string().into());
        param_idx += 1;
    }

    // Get total count
    let count_sql = format!(
        "SELECT COUNT(*) as total FROM admin_action_logs l{}",
        where_clause
    );
    let total: i64 = match db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        &count_sql,
        filter_values.clone(),
    )).await {
        Ok(Some(row)) => row.try_get("", "total").unwrap_or(0),
        _ => 0,
    };

    // Get data
    let data_sql = format!(
        r#"SELECT 
            l.id, l.admin_id, l.action_type, l.target_user_id,
            l.old_value, l.new_value, l.details,
            l.ip_address, l.user_agent, l.created_at,
            COALESCE(a.name, 'system') as admin_username,
            t.name as target_username
        FROM admin_action_logs l
        LEFT JOIN users a ON l.admin_id = a.id
        LEFT JOIN users t ON l.target_user_id = t.id
        {}
        ORDER BY l.created_at DESC LIMIT ${} OFFSET ${}"#,
        where_clause, param_idx, param_idx + 1
    );
    let mut values = filter_values;
    values.push(limit.into());
    values.push(offset.into());

    let result = db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        &data_sql,
        values,
    )).await;

    match result {
        Ok(rows) => {
            let logs: Vec<serde_json::Value> = rows.iter().filter_map(|row| {
                let admin_id: Uuid = row.try_get("", "admin_id").ok()?;
                Some(json!({
                    "id": row.try_get::<Uuid>("", "id").ok()?,
                    "admin_id": admin_id.to_string(),
                    "admin_username": row.try_get::<String>("", "admin_username").ok()?,
                    "action": row.try_get::<String>("", "action_type").ok()?,
                    "target_user_id": row.try_get::<Option<Uuid>>("", "target_user_id").ok().flatten().map(|id| id.to_string()),
                    "target_username": row.try_get::<Option<String>>("", "target_username").ok().flatten(),
                    "old_value": row.try_get::<Option<String>>("", "old_value").ok().flatten(),
                    "new_value": row.try_get::<Option<String>>("", "new_value").ok().flatten(),
                    "details": row.try_get::<Option<serde_json::Value>>("", "details").ok().flatten(),
                    "ip_address": row.try_get::<Option<String>>("", "ip_address").ok().flatten(),
                    "user_agent": row.try_get::<Option<String>>("", "user_agent").ok().flatten(),
                    "created_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").ok()?,
                }))
            }).collect();

            HttpResponse::Ok().json(json!({
                "logs": logs,
                "total": total
            }))
        }
        Err(e) => {
            error!("Failed to fetch admin logs: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to fetch logs"))
        }
    }
}

// GET /api/admin/stats - Get system statistics (admin only)
pub async fn get_system_stats(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    // Get all statistics using sea-orm raw SQL
    let all_stats = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT 
            -- User stats
            (SELECT COUNT(*) FROM users) as total_users,
            (SELECT COUNT(*) FROM users WHERE is_admin = true) as admin_users,
            (SELECT COUNT(*) FROM users WHERE tier_name = 'free') as free_users,
            (SELECT COUNT(*) FROM users WHERE tier_name = 'economy') as economy_users,
            (SELECT COUNT(*) FROM users WHERE tier_name = 'business') as business_users,
            (SELECT COUNT(*) FROM users WHERE tier_name = 'premium') as premium_users,
            (SELECT COUNT(*) FROM users WHERE created_at >= NOW() - INTERVAL '24 hours') as new_users_24h,
            (SELECT COUNT(*) FROM users WHERE last_login_at >= NOW() - INTERVAL '24 hours') as active_users_24h,
            -- Video stats
            (SELECT COUNT(*) FROM videos) as total_videos,
            (SELECT COUNT(*) FROM videos WHERE source = 'upload') as uploaded_videos,
            (SELECT COUNT(*) FROM videos WHERE source = 'youtube') as youtube_videos,
            (SELECT COALESCE(SUM(file_size_bytes), 0) FROM videos)::bigint + (SELECT COALESCE(SUM(output_file_size_bytes), 0) FROM jobs WHERE status = 'completed')::bigint as total_storage_bytes,
            (SELECT COUNT(*) FROM videos WHERE uploaded_at >= NOW() - INTERVAL '24 hours') as new_videos_24h,
            -- Job stats
            (SELECT COUNT(*) FROM jobs) as total_jobs,
            (SELECT COUNT(*) FROM jobs WHERE status = 'pending') as pending_jobs,
            (SELECT COUNT(*) FROM jobs WHERE status = 'processing') as processing_jobs,
            (SELECT COUNT(*) FROM jobs WHERE status = 'completed') as completed_jobs,
            (SELECT COUNT(*) FROM jobs WHERE status = 'failed') as failed_jobs,
            (SELECT COUNT(*) FROM jobs WHERE created_at >= NOW() - INTERVAL '24 hours') as new_jobs_24h,
            (SELECT AVG(processing_time_seconds) FROM jobs WHERE processing_time_seconds IS NOT NULL) as avg_processing_time,
            -- Token stats
            (SELECT COALESCE(SUM(tokens_balance), 0) FROM users) as total_tokens_in_system,
            (SELECT COUNT(*) FROM users WHERE tokens_balance > 0) as users_with_tokens
        "#,
        vec![],
    )).await;

    match all_stats {
        Ok(Some(row)) => {
            let total_storage: i64 = row.try_get("", "total_storage_bytes").unwrap_or(0);
            let total_tokens: i64 = row.try_get("", "total_tokens_in_system").unwrap_or(0);
            
            let stats = json!({
                "total_users": row.try_get::<i64>("", "total_users").unwrap_or(0),
                "total_jobs": row.try_get::<i64>("", "total_jobs").unwrap_or(0),
                "active_jobs": row.try_get::<i64>("", "processing_jobs").unwrap_or(0),
                "total_storage_bytes": total_storage,
                "users": {
                    "total": row.try_get::<i64>("", "total_users").unwrap_or(0),
                    "admins": row.try_get::<i64>("", "admin_users").unwrap_or(0),
                    "by_tier": {
                        "free": row.try_get::<i64>("", "free_users").unwrap_or(0),
                        "economy": row.try_get::<i64>("", "economy_users").unwrap_or(0),
                        "business": row.try_get::<i64>("", "business_users").unwrap_or(0),
                        "premium": row.try_get::<i64>("", "premium_users").unwrap_or(0),
                    },
                    "new_24h": row.try_get::<i64>("", "new_users_24h").unwrap_or(0),
                    "active_24h": row.try_get::<i64>("", "active_users_24h").unwrap_or(0),
                },
                "videos": {
                    "total": row.try_get::<i64>("", "total_videos").unwrap_or(0),
                    "uploaded": row.try_get::<i64>("", "uploaded_videos").unwrap_or(0),
                    "youtube": row.try_get::<i64>("", "youtube_videos").unwrap_or(0),
                    "total_storage_gb": total_storage as f64 / 1_073_741_824.0,
                    "new_24h": row.try_get::<i64>("", "new_videos_24h").unwrap_or(0),
                },
                "jobs": {
                    "total": row.try_get::<i64>("", "total_jobs").unwrap_or(0),
                    "pending": row.try_get::<i64>("", "pending_jobs").unwrap_or(0),
                    "processing": row.try_get::<i64>("", "processing_jobs").unwrap_or(0),
                    "completed": row.try_get::<i64>("", "completed_jobs").unwrap_or(0),
                    "failed": row.try_get::<i64>("", "failed_jobs").unwrap_or(0),
                    "new_24h": row.try_get::<i64>("", "new_jobs_24h").unwrap_or(0),
                    "avg_processing_time_seconds": row.try_get::<Option<f64>>("", "avg_processing_time").ok().flatten(),
                },
                "tokens": {
                    "total_in_system": total_tokens,
                    "users_with_tokens": row.try_get::<i64>("", "users_with_tokens").unwrap_or(0),
                }
            });

            HttpResponse::Ok().json(stats)
        }
        Ok(None) => {
            HttpResponse::Ok().json(json!({
                "total_users": 0,
                "total_jobs": 0,
                "active_jobs": 0,
                "total_storage_bytes": 0
            }))
        }
        Err(e) => {
            error!("Failed to fetch stats: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to fetch statistics"))
        }
    }
}

// POST /api/admin/users/{id}/tokens - Add or remove tokens (admin only)
pub async fn adjust_user_tokens(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
    body: web::Json<serde_json::Value>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = path.into_inner();
    let amount = match body.get("amount").and_then(|v| v.as_f64()) {
        Some(a) => a,
        None => return HttpResponse::BadRequest().json(ErrorResponse::new("Amount is required")),
    };

    let reason = body.get("reason").and_then(|v| v.as_str()).unwrap_or("Admin adjustment");

    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Get current balance
    let current_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT tokens_balance::double precision as tokens_balance FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    let old_balance = match current_result {
        Ok(Some(row)) => row.try_get::<f64>("", "tokens_balance").unwrap_or(0.0),
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to fetch user: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    let new_balance = old_balance + amount;

    if new_balance < 0.0 {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Insufficient balance"));
    }

    // Update balance
    let update_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE users SET tokens_balance = tokens_balance + $1 WHERE id = $2",
        vec![amount.into(), target_user_id.into()],
    )).await;

    if let Err(e) = update_result {
        error!("Failed to update tokens: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to update tokens"));
    }

    // Create transaction record
    let tx_id = Uuid::new_v4();
    let transaction_type = if amount > 0.0 { "admin_credit" } else { "admin_debit" };
    
    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        INSERT INTO token_transactions (id, user_id, amount, balance_after, transaction_type, description)
        VALUES ($1, $2, $3, $4, $5, $6)
        "#,
        vec![
            tx_id.into(),
            target_user_id.into(),
            amount.into(),
            new_balance.into(),
            transaction_type.into(),
            reason.into(),
        ],
    )).await;

    // Log admin action
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let details = serde_json::json!({
        "reason": reason,
        "amount": amount,
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "ADJUST_TOKENS",
        Some(target_user_id),
        Some(old_balance.to_string()),
        Some(new_balance.to_string()),
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    info!("Admin {} adjusted tokens for user {} by {}: {} -> {}", 
          admin_id, target_user_id, amount, old_balance, new_balance);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "Tokens adjusted successfully",
        "old_balance": old_balance,
        "new_balance": new_balance,
        "amount": amount
    }))
}

// DELETE /api/admin/users/{id} - Delete user account (admin only)
pub async fn delete_user(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
    body: web::Json<serde_json::Value>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = path.into_inner();
    let reason = body.get("reason").and_then(|v| v.as_str()).unwrap_or("Admin deletion");

    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Prevent self-deletion
    if admin_id == target_user_id {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Cannot delete your own account"));
    }

    // Get user info before deletion
    let user_info = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT username, email, is_admin FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    let (username, email, is_admin) = match user_info {
        Ok(Some(row)) => (
            row.try_get::<String>("", "username").unwrap_or_default(),
            row.try_get::<String>("", "email").unwrap_or_default(),
            row.try_get::<bool>("", "is_admin").unwrap_or(false),
        ),
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to fetch user: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    // Log admin action BEFORE deletion (to avoid FK violation)
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let details = serde_json::json!({
        "reason": reason,
        "username": username,
        "email": email,
        "was_admin": is_admin,
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "DELETE_USER",
        Some(target_user_id),
        Some(email.clone()),
        None,
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    // Delete user (CASCADE will handle related records)
    let delete_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "DELETE FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    if let Err(e) = delete_result {
        error!("Failed to delete user: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to delete user"));
    }

    info!("Admin {} deleted user {}: {}", admin_id, target_user_id, email);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "User deleted successfully",
        "username": username,
        "email": email
    }))
}

// GET /api/admin/users/{id} - Get detailed user info (admin only)
pub async fn get_user_details(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let user_id = path.into_inner();

    // Get user info
    let user_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT 
            u.id, u.username, u.email, u.tier_name::text as tier_name, u.priority,
            u.is_admin, u.admin_since, u.tokens_balance::double precision as tokens_balance,
            u.videos_processed_current_month, u.storage_used_bytes,
            u.created_at, u.last_login_at, u.registration_ip, u.last_login_ip,
            COUNT(DISTINCT v.id) as total_videos,
            COUNT(DISTINCT j.id) as total_jobs,
            COUNT(DISTINCT j.id) FILTER (WHERE j.status = 'completed') as completed_jobs,
            COUNT(DISTINCT j.id) FILTER (WHERE j.status = 'failed') as failed_jobs,
            COALESCE((SELECT SUM(ABS(amount)) FROM token_transactions 
                      WHERE user_id = u.id AND transaction_type = 'deduct'), 0.0)::double precision as tokens_spent_total
        FROM users u
        LEFT JOIN videos v ON v.user_id = u.id
        LEFT JOIN jobs j ON j.user_id = u.id
        WHERE u.id = $1
        GROUP BY u.id
        "#,
        vec![user_id.into()],
    )).await;

    match user_result {
        Ok(Some(row)) => {
            let details = serde_json::json!({
                "id": row.try_get::<Uuid>("", "id").ok(),
                "username": row.try_get::<String>("", "username").ok(),
                "email": row.try_get::<String>("", "email").ok(),
                "tier_name": row.try_get::<String>("", "tier_name").ok(),
                "priority": row.try_get::<i32>("", "priority").ok(),
                "is_admin": row.try_get::<bool>("", "is_admin").ok(),
                "admin_since": row.try_get::<chrono::DateTime<chrono::Utc>>("", "admin_since").ok(),
                "tokens_balance": row.try_get::<f64>("", "tokens_balance").ok(),
                "tokens_spent_total": row.try_get::<f64>("", "tokens_spent_total").ok(),
                "videos_processed_current_month": row.try_get::<i32>("", "videos_processed_current_month").ok(),
                "storage_used_bytes": row.try_get::<i64>("", "storage_used_bytes").ok(),
                "created_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").ok(),
                "last_login_at": row.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "last_login_at").ok().flatten(),
                "registration_ip": row.try_get::<Option<String>>("", "registration_ip").ok().flatten(),
                "last_login_ip": row.try_get::<Option<String>>("", "last_login_ip").ok().flatten(),
                "stats": {
                    "total_videos": row.try_get::<i64>("", "total_videos").ok(),
                    "total_jobs": row.try_get::<i64>("", "total_jobs").ok(),
                    "completed_jobs": row.try_get::<i64>("", "completed_jobs").ok(),
                    "failed_jobs": row.try_get::<i64>("", "failed_jobs").ok(),
                }
            });

            HttpResponse::Ok().json(details)
        }
        Ok(None) => HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to fetch user details: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"))
        }
    }
}

// ============================================================================
// TIER LIMITS MANAGEMENT
// ============================================================================

use serde::{Deserialize, Serialize};
use sea_orm::FromQueryResult;

#[derive(Debug, Serialize, Deserialize)]
pub struct TierLimit {
    pub tier_name: String,
    pub priority: i32,
    pub max_resolution_height: i32,
    pub max_fps: i32,
    pub max_duration_seconds: i32,
    pub default_tokens: f64,
    pub max_storage_bytes: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateTierLimitRequest {
    pub max_resolution_height: Option<i32>,
    pub max_fps: Option<i32>,
    pub max_duration_seconds: Option<i32>,
    pub default_tokens: Option<f64>,
    pub max_storage_bytes: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct TierLimitsResponse {
    pub tiers: Vec<TierLimit>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateTierLimitResponse {
    pub success: bool,
    pub tier: Option<TierLimit>,
    pub error: Option<String>,
}

/// Check if user is admin
fn is_admin(claims: &Claims) -> bool {
    claims.has_admin_access()
}

/// GET /api/admin/tier-limits - Get all tier limits
pub async fn get_tier_limits(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> HttpResponse {
    // Extract user claims
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => {
            return HttpResponse::Unauthorized()
                .json(ErrorResponse::new("Unauthorized"));
        }
    };

    // Check admin status
    if !is_admin(&claims) {
        return HttpResponse::Forbidden()
            .json(ErrorResponse::new("Admin access required"));
    }

    // Query all tier limits using sea-orm
    let result = db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT 
            tier_name,
            priority,
            max_resolution_height,
            max_fps,
            max_duration_seconds,
            default_tokens::double precision as default_tokens,
            max_storage_bytes
        FROM tier_limits
        ORDER BY priority ASC
        "#,
        vec![],
    )).await;

    match result {
        Ok(rows) => {
            let tiers: Vec<TierLimit> = rows.iter().filter_map(|row| {
                Some(TierLimit {
                    tier_name: row.try_get("", "tier_name").ok()?,
                    priority: row.try_get("", "priority").ok()?,
                    max_resolution_height: row.try_get("", "max_resolution_height").ok()?,
                    max_fps: row.try_get("", "max_fps").ok()?,
                    max_duration_seconds: row.try_get("", "max_duration_seconds").ok()?,
                    default_tokens: row.try_get("", "default_tokens").ok()?,
                    max_storage_bytes: row.try_get("", "max_storage_bytes").ok()?,
                })
            }).collect();
            HttpResponse::Ok().json(tiers)
        }
        Err(e) => {
            error!("Failed to query tier limits: {}", e);
            HttpResponse::InternalServerError()
                .json(ErrorResponse::new("Failed to fetch tier limits"))
        }
    }
}

/// PUT /api/admin/tier-limits/:tier_name - Update tier limits
pub async fn update_tier_limit(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    tier_name: web::Path<String>,
    update_req: web::Json<UpdateTierLimitRequest>,
) -> HttpResponse {
    // Extract user claims
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => {
            return HttpResponse::Unauthorized()
                .json(ErrorResponse::new("Unauthorized"));
        }
    };

    // Check admin status
    if !is_admin(&claims) {
        return HttpResponse::Forbidden()
            .json(ErrorResponse::new("Admin access required"));
    }

    let tier_name_str = tier_name.into_inner();
    info!("Admin {} updating tier limits for: {}", claims.sub, tier_name_str);

    // Build dynamic UPDATE statement based on provided fields
    let mut updates = vec![];
    let mut params: Vec<sea_orm::Value> = vec![tier_name_str.clone().into()];

    if let Some(height) = update_req.max_resolution_height {
        updates.push(format!("max_resolution_height = ${}", params.len() + 1));
        params.push(height.into());
    }

    if let Some(fps) = update_req.max_fps {
        updates.push(format!("max_fps = ${}", params.len() + 1));
        params.push(fps.into());
    }

    if let Some(duration) = update_req.max_duration_seconds {
        updates.push(format!("max_duration_seconds = ${}", params.len() + 1));
        params.push(duration.into());
    }

    if let Some(tokens) = update_req.default_tokens {
        updates.push(format!("default_tokens = ${}", params.len() + 1));
        params.push(tokens.into());
    }

    if let Some(storage) = update_req.max_storage_bytes {
        updates.push(format!("max_storage_bytes = ${}", params.len() + 1));
        params.push(storage.into());
    }

    if updates.is_empty() {
        return HttpResponse::BadRequest()
            .json(ErrorResponse::new("No fields to update"));
    }

    // Add updated_at timestamp
    updates.push("updated_at = NOW()".to_string());

    let update_sql = format!(
        "UPDATE tier_limits SET {} WHERE tier_name = $1",
        updates.join(", ")
    );

    // Execute update
    match db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        &update_sql,
        params,
    )).await {
        Ok(_) => {
            // Fetch updated tier limits
            #[derive(Debug, FromQueryResult)]
            struct TierLimitRow {
                tier_name: String,
                priority: i32,
                max_resolution_height: i32,
                max_fps: i32,
                max_duration_seconds: i32,
                default_tokens: String,
                max_storage_bytes: i64,
            }

            let fetch_result = db.query_one(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                r#"
                SELECT 
                    tier_name,
                    priority,
                    max_resolution_height,
                    max_fps,
                    max_duration_seconds,
                    default_tokens::text as default_tokens,
                    max_storage_bytes
                FROM tier_limits
                WHERE tier_name = $1
                "#,
                vec![tier_name_str.into()],
            )).await;

            match fetch_result {
                Ok(Some(row)) => {
                    match TierLimitRow::from_query_result(&row, "") {
                        Ok(r) => {
                            let tier = TierLimit {
                                tier_name: r.tier_name,
                                priority: r.priority,
                                max_resolution_height: r.max_resolution_height,
                                max_fps: r.max_fps,
                                max_duration_seconds: r.max_duration_seconds,
                                default_tokens: r.default_tokens.parse().unwrap_or(0.0),
                                max_storage_bytes: r.max_storage_bytes,
                            };

                            info!("Tier limits updated successfully: {:?}", tier);
                            
                            // Log admin action
                            let _ = log_admin_action(
                                &db,
                                Uuid::parse_str(&claims.sub).unwrap_or_else(|_| Uuid::nil()),
                                "update_tier_limits",
                                None,
                                None,
                                Some(tier.tier_name.clone()),
                                Some(serde_json::to_value(&update_req).unwrap_or(serde_json::json!({}))),
                                None,
                                None,
                            ).await;

                            HttpResponse::Ok().json(UpdateTierLimitResponse {
                                success: true,
                                tier: Some(tier),
                                error: None,
                            })
                        }
                        Err(e) => {
                            error!("Failed to parse tier limit row: {}", e);
                            HttpResponse::InternalServerError()
                                .json(UpdateTierLimitResponse {
                                    success: false,
                                    tier: None,
                                    error: Some("Failed to fetch updated tier".to_string()),
                                })
                        }
                    }
                }
                Ok(None) => {
                    HttpResponse::NotFound()
                        .json(UpdateTierLimitResponse {
                            success: false,
                            tier: None,
                            error: Some("Tier not found".to_string()),
                        })
                }
                Err(e) => {
                    error!("Failed to fetch updated tier: {}", e);
                    HttpResponse::InternalServerError()
                        .json(UpdateTierLimitResponse {
                            success: false,
                            tier: None,
                            error: Some("Failed to fetch updated tier".to_string()),
                        })
                }
            }
        }
        Err(e) => {
            error!("Failed to update tier limits: {}", e);
            HttpResponse::InternalServerError()
                .json(UpdateTierLimitResponse {
                    success: false,
                    tier: None,
                    error: Some(format!("Update failed: {}", e)),
                })
        }
    }
}

/// GET /admin-api/users/{id}/videos - Get user's videos
pub async fn get_user_videos(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    user_id: web::Path<Uuid>,
    query: web::Query<std::collections::HashMap<String, String>>,
) -> HttpResponse {
    use sea_orm::{Statement, ConnectionTrait};
    
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !is_admin(&claims) {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let user_id = user_id.into_inner();
    let limit: i64 = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
    let offset: i64 = query.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);

    let result = db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT 
            id, user_id, original_filename, file_path, format,
            width, height, duration_seconds, file_size_bytes, created_at
        FROM videos
        WHERE user_id = $1
        ORDER BY created_at DESC
        LIMIT $2 OFFSET $3
        "#,
        vec![user_id.into(), limit.into(), offset.into()],
    )).await;

    match result {
        Ok(rows) => {
            let videos: Vec<serde_json::Value> = rows.iter().map(|r| {
                json!({
                    "id": r.try_get::<Uuid>("", "id").unwrap(),
                    "user_id": r.try_get::<Uuid>("", "user_id").unwrap(),
                    "original_filename": r.try_get::<String>("", "original_filename").unwrap(),
                    "file_path": r.try_get::<String>("", "file_path").unwrap(),
                    "format": r.try_get::<String>("", "format").unwrap(),
                    "width": r.try_get::<i32>("", "width").unwrap(),
                    "height": r.try_get::<i32>("", "height").unwrap(),
                    "duration_seconds": r.try_get::<f64>("", "duration_seconds").unwrap(),
                    "file_size_bytes": r.try_get::<i64>("", "file_size_bytes").unwrap(),
                    "created_at": r.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").unwrap(),
                })
            }).collect();

            HttpResponse::Ok().json(json!({
                "user_id": user_id,
                "videos": videos,
                "total": videos.len()
            }))
        }
        Err(e) => {
            error!("Failed to get user videos: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to fetch videos"))
        }
    }
}

/// GET /admin-api/users/{id}/jobs - Get user's jobs
pub async fn get_user_jobs(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    user_id: web::Path<Uuid>,
    query: web::Query<std::collections::HashMap<String, String>>,
) -> HttpResponse {
    use sea_orm::{Statement, ConnectionTrait};
    
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !is_admin(&claims) {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let user_id = user_id.into_inner();
    let limit: i64 = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
    let offset: i64 = query.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);

    let result = db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT 
            j.id, j.user_id, j.status::text as status, j.output_path,
            j.processing_time_seconds, j.created_at, j.completed_at,
            v.original_filename as input_filename
        FROM jobs j
        JOIN videos v ON v.id = j.input_video_id
        WHERE j.user_id = $1
        ORDER BY j.created_at DESC
        LIMIT $2 OFFSET $3
        "#,
        vec![user_id.into(), limit.into(), offset.into()],
    )).await;

    match result {
        Ok(rows) => {
            let jobs: Vec<serde_json::Value> = rows.iter().map(|r| {
                json!({
                    "id": r.try_get::<Uuid>("", "id").unwrap(),
                    "user_id": r.try_get::<Uuid>("", "user_id").unwrap(),
                    "status": r.try_get::<String>("", "status").unwrap(),
                    "output_path": r.try_get::<Option<String>>("", "output_path").ok().flatten(),
                    "processing_time_seconds": r.try_get::<Option<f64>>("", "processing_time_seconds").ok().flatten(),
                    "created_at": r.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").unwrap(),
                    "completed_at": r.try_get::<Option<chrono::DateTime<chrono::Utc>>>("", "completed_at").ok().flatten(),
                    "input_filename": r.try_get::<String>("", "input_filename").unwrap(),
                })
            }).collect();

            HttpResponse::Ok().json(json!({
                "user_id": user_id,
                "jobs": jobs,
                "total": jobs.len()
            }))
        }
        Err(e) => {
            error!("Failed to get user jobs: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to fetch jobs"))
        }
    }
}

/// GET /admin-api/partitions - View database partitions
pub async fn get_partitions(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse> {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return Ok(HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized"))),
    };

    if !claims.has_admin_access() {
        return Ok(HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required")));
    }

    // Query partitions for archived_files and jobs tables using sea-orm
    let partitions = db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        SELECT 
            schemaname,
            tablename,
            pg_size_pretty(pg_total_relation_size(schemaname||'.'||tablename)) as size,
            split_part(tablename, '_', array_length(string_to_array(tablename, '_'), 1)) as partition_suffix,
            pg_get_expr(c.relpartbound, c.oid, true) as partition_range
        FROM pg_tables
        LEFT JOIN pg_class c ON c.relname = tablename
        WHERE schemaname = 'public' 
          AND (tablename LIKE 'archived_files_%' OR tablename LIKE 'jobs_%')
          AND tablename != 'archived_files'
          AND tablename != 'jobs'
        ORDER BY tablename
        "#,
        vec![],
    )).await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let mut result = vec![];
    let now = chrono::Utc::now();

    for row in partitions {
        let table_name: String = row.try_get("", "tablename").unwrap_or_default();
        let size: String = row.try_get("", "size").unwrap_or_default();
        let partition_range: Option<String> = row.try_get("", "partition_range").ok();
        
        // Parse partition dates from range (e.g., "FOR VALUES FROM ('2025-01-01') TO ('2025-02-01')")
        let (from_date, to_date, is_expiring_soon) = if let Some(range) = &partition_range {
            let dates: Vec<&str> = range.split('\'').filter(|s| !s.is_empty() && s.len() == 10).collect();
            if dates.len() >= 2 {
                let from = dates[0];
                let to = dates.get(1).unwrap_or(&"");
                
                // Check if partition ends within 30 days
                let to_date_parsed = chrono::NaiveDate::parse_from_str(to, "%Y-%m-%d").ok();
                let days_until_end = if let Some(end) = to_date_parsed {
                    (end - now.date_naive()).num_days()
                } else {
                    999
                };
                
                (Some(from.to_string()), Some(to.to_string()), days_until_end < 30)
            } else {
                (None, None, false)
            }
        } else {
            (None, None, false)
        };

        result.push(json!({
            "table": table_name,
            "size": size,
            "from_date": from_date,
            "to_date": to_date,
            "partition_range": partition_range,
            "is_expiring_soon": is_expiring_soon
        }));
    }

    // Count expiring partitions
    let expiring_count = result.iter().filter(|p| p["is_expiring_soon"].as_bool().unwrap_or(false)).count();

    Ok(HttpResponse::Ok().json(json!({
        "partitions": result,
        "total": result.len(),
        "expiring_soon": expiring_count,
        "warning": if expiring_count > 0 {
            Some(format!("{} partition(s) will end within 30 days. Consider extending partitions.", expiring_count))
        } else {
            None
        }
    })))
}

// ============================================================================
// USER BAN SYSTEM
// ============================================================================

#[derive(Debug, Serialize, Deserialize)]
pub struct BanUserRequest {
    pub reason: String,
    pub ban_ip: Option<bool>,
    pub ban_email: Option<bool>,
    pub delete_videos: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UnbanUserRequest {
    pub reason: Option<String>,
}

/// POST /admin-api/users/{id}/ban - Ban a user
pub async fn ban_user(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    user_id: web::Path<Uuid>,
    body: web::Json<BanUserRequest>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = user_id.into_inner();
    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Prevent self-ban
    if admin_id == target_user_id {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Cannot ban yourself"));
    }

    // Get user details
    let user_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT email, is_banned, is_admin FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    let (email, already_banned, is_target_admin) = match user_result {
        Ok(Some(row)) => (
            row.try_get::<String>("", "email").unwrap_or_default(),
            row.try_get::<bool>("", "is_banned").unwrap_or(false),
            row.try_get::<bool>("", "is_admin").unwrap_or(false),
        ),
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to fetch user: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    if already_banned {
        return HttpResponse::BadRequest().json(ErrorResponse::new("User is already banned"));
    }

    // Ban the user
    let ban_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        UPDATE users 
        SET is_banned = TRUE, 
            banned_at = NOW(), 
            ban_reason = $1, 
            banned_by = $2
        WHERE id = $3
        "#,
        vec![
            body.reason.clone().into(),
            admin_id.into(),
            target_user_id.into(),
        ],
    )).await;

    if let Err(e) = ban_result {
        error!("Failed to ban user: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to ban user"));
    }

    // Optionally ban email
    if body.ban_email.unwrap_or(false) {
        let _ = db.execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            r#"
            INSERT INTO banned_emails (email, banned_by, reason)
            VALUES ($1, $2, $3)
            ON CONFLICT (email) DO NOTHING
            "#,
            vec![
                email.clone().into(),
                admin_id.into(),
                body.reason.clone().into(),
            ],
        )).await;
    }

    // Optionally ban IP
    if body.ban_ip.unwrap_or(false) {
        if let Some(ip) = req.peer_addr().map(|addr| addr.ip().to_string()) {
            let _ = db.execute(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                r#"
                INSERT INTO banned_ips (ip_address, banned_by, reason)
                VALUES ($1::inet, $2, $3)
                ON CONFLICT (ip_address) DO NOTHING
                "#,
                vec![
                    ip.into(),
                    admin_id.into(),
                    body.reason.clone().into(),
                ],
            )).await;
        }
    }

    // Optionally delete user's videos
    let mut deleted_videos = 0;
    if body.delete_videos.unwrap_or(true) {
        // Get all video paths first
        let videos_result = db.query_all(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id, file_path FROM videos WHERE user_id = $1",
            vec![target_user_id.into()],
        )).await;

        if let Ok(videos) = videos_result {
            for video_row in videos {
                let video_id: Uuid = video_row.try_get("", "id").unwrap();
                let file_path: String = video_row.try_get("", "file_path").unwrap();

                // Delete physical file
                if let Err(e) = std::fs::remove_file(&file_path) {
                    tracing::warn!("Failed to delete video file {}: {}", file_path, e);
                }

                // Delete from database (CASCADE will delete related jobs)
                let _ = db.execute(Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Postgres,
                    "DELETE FROM videos WHERE id = $1",
                    vec![video_id.into()],
                )).await;

                deleted_videos += 1;
            }
        }
    }

    // Log admin action
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let details = serde_json::json!({
        "reason": body.reason,
        "email": email,
        "is_admin": is_target_admin,
        "ban_ip": body.ban_ip.unwrap_or(false),
        "ban_email": body.ban_email.unwrap_or(false),
        "deleted_videos": deleted_videos,
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "BAN_USER",
        Some(target_user_id),
        Some("active".to_string()),
        Some("banned".to_string()),
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    info!("Admin {} banned user {}: {}", admin_id, target_user_id, body.reason);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "User banned successfully",
        "user_id": target_user_id,
        "email": email,
        "deleted_videos": deleted_videos,
        "banned_ip": body.ban_ip.unwrap_or(false),
        "banned_email": body.ban_email.unwrap_or(false),
    }))
}

/// POST /admin-api/users/{id}/unban - Unban a user
pub async fn unban_user(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    user_id: web::Path<Uuid>,
    body: Option<web::Json<UnbanUserRequest>>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = user_id.into_inner();
    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Check if user is banned
    let user_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT email, is_banned FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    let (email, is_banned) = match user_result {
        Ok(Some(row)) => (
            row.try_get::<String>("", "email").unwrap_or_default(),
            row.try_get::<bool>("", "is_banned").unwrap_or(false),
        ),
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to fetch user: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    if !is_banned {
        return HttpResponse::BadRequest().json(ErrorResponse::new("User is not banned"));
    }

    // Unban the user
    let unban_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        UPDATE users 
        SET is_banned = FALSE, 
            banned_at = NULL, 
            ban_reason = NULL, 
            banned_by = NULL
        WHERE id = $1
        "#,
        vec![target_user_id.into()],
    )).await;

    if let Err(e) = unban_result {
        error!("Failed to unban user: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to unban user"));
    }

    // Remove email from banned_emails
    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "DELETE FROM banned_emails WHERE email = $1",
        vec![email.clone().into()],
    )).await;

    // Log admin action
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let reason = body.as_ref().and_then(|b| b.reason.clone()).unwrap_or_else(|| "Admin unban".to_string());

    let details = serde_json::json!({
        "reason": reason,
        "email": email,
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "UNBAN_USER",
        Some(target_user_id),
        Some("banned".to_string()),
        Some("active".to_string()),
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    info!("Admin {} unbanned user {}", admin_id, target_user_id);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "User unbanned successfully",
        "user_id": target_user_id,
        "email": email,
    }))
}

/// POST /admin-api/users/{id}/change-password - Change user password (admin only)
pub async fn change_user_password(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    user_id: web::Path<Uuid>,
    body: web::Json<ChangePasswordRequest>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let target_user_id = user_id.into_inner();
    let admin_id = match Uuid::parse_str(&claims.sub) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid admin ID")),
    };

    // Validate password length
    if body.new_password.len() < 6 {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Password must be at least 6 characters long"));
    }

    if body.new_password.len() > 128 {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Password must be at most 128 characters long"));
    }

    // Check if user exists
    let user_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT email, username FROM users WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    let (email, username) = match user_result {
        Ok(Some(row)) => (
            row.try_get::<String>("", "email").unwrap_or_default(),
            row.try_get::<String>("", "username").unwrap_or_default(),
        ),
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("User not found")),
        Err(e) => {
            error!("Failed to fetch user: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    // Hash the new password
    let new_password = body.new_password.clone();
    let password_hash = match tokio::task::spawn_blocking(move || {
        password::hash_password(&new_password)
    }).await {
        Ok(Ok(hash)) => hash,
        Ok(Err(e)) => {
            error!("Failed to hash password: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to hash password"));
        }
        Err(e) => {
            error!("Task join error: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Internal error"));
        }
    };

    // Update password in database
    let update_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE users SET password_hash = $1 WHERE id = $2",
        vec![password_hash.into(), target_user_id.into()],
    )).await;

    if let Err(e) = update_result {
        error!("Failed to update password: {}", e);
        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to update password"));
    }

    // Invalidate refresh tokens so user has to re-login
    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE users SET refresh_token = NULL, refresh_token_expires_at = NULL WHERE id = $1",
        vec![target_user_id.into()],
    )).await;

    // Log admin action
    let ip = req.peer_addr().map(|addr| addr.ip().to_string());
    let user_agent = req.headers().get("user-agent").and_then(|h| h.to_str().ok()).map(|s| s.to_string());

    let details = serde_json::json!({
        "reason": body.reason,
        "target_email": email,
        "target_username": username,
        "changed_by": claims.username.as_deref().unwrap_or("unknown"),
    });

    if let Err(e) = log_admin_action(
        &db,
        admin_id,
        "CHANGE_PASSWORD",
        Some(target_user_id),
        None,
        None,
        Some(details),
        ip,
        user_agent,
    ).await {
        error!("Failed to log admin action: {}", e);
    }

    info!("Admin {} changed password for user {} ({})", admin_id, target_user_id, email);

    HttpResponse::Ok().json(serde_json::json!({
        "message": "Password changed successfully",
        "user_id": target_user_id,
        "email": email,
    }))
}
