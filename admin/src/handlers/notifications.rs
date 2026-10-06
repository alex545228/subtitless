use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use sea_orm::{DatabaseConnection, Statement, ConnectionTrait};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;
use chrono::Utc;

use crate::config::Config;
use crate::models::{Claims, ErrorResponse};

// ─── DTOs ────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct NotificationsQuery {
    pub page:    Option<u64>,
    pub limit:   Option<u64>,
    pub channel: Option<String>,
    pub type_:   Option<String>,
    pub user_id: Option<String>,
}

#[derive(Deserialize)]
pub struct BroadcastRequest {
    pub message:  String,
    pub type_:    String,  // e.g. "admin_broadcast"
    pub channels: Vec<String>, // ["in_app", "email", ...]
    pub target:   BroadcastTarget,
}

#[derive(Deserialize)]
pub struct BroadcastTarget {
    pub tier: Option<String>,  // None = all users
}

#[derive(Deserialize)]
pub struct UpdateTemplateRequest {
    pub subject:       Option<String>,
    pub body_template: Option<String>,
    pub is_active:     Option<bool>,
}

#[derive(Deserialize)]
pub struct TestSendRequest {
    pub user_id: String,
    pub message: String,
    pub type_:   String,
    pub channel: String,
}

// ─── Handlers ────────────────────────────────────────────────────────────────

/// GET /admin-api/notifications
/// Paginated list of all user_notifications with optional filters.
pub async fn list_notifications(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    query: web::Query<NotificationsQuery>,
) -> HttpResponse {
    if let Some(claims) = req.extensions().get::<Claims>().cloned() {
        if !claims.has_admin_access() {
            return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
        }
    } else {
        return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized"));
    }

    let page  = query.page.unwrap_or(1).max(1);
    let limit = query.limit.unwrap_or(50).min(200);
    let offset = (page - 1) * limit;

    // Build dynamic WHERE clauses
    let mut where_parts: Vec<String> = Vec::new();
    let mut params: Vec<sea_orm::Value> = Vec::new();
    let mut idx = 1usize;

    if let Some(ref ch) = query.channel {
        if ch != "all" && !ch.is_empty() {
            where_parts.push(format!("n.channel = ${}", idx));
            params.push(ch.clone().into());
            idx += 1;
        }
    }
    if let Some(ref ty) = query.type_ {
        if ty != "all" && !ty.is_empty() {
            where_parts.push(format!("n.notification_type = ${}", idx));
            params.push(ty.clone().into());
            idx += 1;
        }
    }
    if let Some(ref uid) = query.user_id {
        if !uid.is_empty() {
            if let Ok(uuid) = Uuid::parse_str(uid) {
                where_parts.push(format!("n.user_id = ${}", idx));
                params.push(uuid.into());
                idx += 1;
            }
        }
    }

    let where_sql = if where_parts.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_parts.join(" AND "))
    };

    let count_sql = format!(
        "SELECT COUNT(*) as cnt FROM notifications n {}",
        where_sql
    );

    let data_sql = format!(
        r#"SELECT
            n.id, n.user_id, u.email as user_email, u.name as username,
            n.notification_type as type_, n.title, n.message, n.channel, n.is_read,
            n.external_sent, n.external_sent_at, n.created_at
           FROM notifications n
           LEFT JOIN users u ON u.id = n.user_id
           {}
           ORDER BY n.created_at DESC
           LIMIT ${} OFFSET ${}"#,
        where_sql, idx, idx + 1
    );
    params.push((limit as i64).into());
    params.push((offset as i64).into());

    let count_params = if params.len() >= 2 { params[..params.len()-2].to_vec() } else { params.clone() };
    let count_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres, &count_sql, count_params,
    )).await;

    let total: i64 = match count_result {
        Ok(Some(row)) => row.try_get("", "cnt").unwrap_or(0),
        _ => 0,
    };

    let rows_result = db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres, &data_sql, params,
    )).await;

    match rows_result {
        Ok(rows) => {
            let items: Vec<serde_json::Value> = rows.iter().map(|r| json!({
                "id":             r.try_get::<Uuid>("", "id").ok(),
                "user_id":        r.try_get::<Uuid>("", "user_id").ok(),
                "user_email":     r.try_get::<String>("", "user_email").ok(),
                "username":       r.try_get::<String>("", "username").ok(),
                "type":           r.try_get::<String>("", "type_").ok(),
                "message":        r.try_get::<String>("", "message").ok(),
                "channel":        r.try_get::<String>("", "channel").ok(),
                "is_read":        r.try_get::<bool>("", "is_read").ok(),
                "external_sent":  r.try_get::<bool>("", "external_sent").ok(),
                "external_sent_at": r.try_get::<chrono::DateTime<Utc>>("", "external_sent_at").ok(),
                "created_at":     r.try_get::<chrono::DateTime<Utc>>("", "created_at").ok(),
            })).collect();

            HttpResponse::Ok().json(json!({
                "items": items,
                "total": total,
                "page":  page,
                "limit": limit,
                "pages": ((total as f64) / (limit as f64)).ceil() as i64,
            }))
        }
        Err(e) => {
            tracing::error!("DB error listing notifications: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("DB error"))
        }
    }
}

/// POST /admin-api/notifications/broadcast
/// Insert notifications for all users (or filtered by tier) across given channels.
pub async fn broadcast_notification(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    body: web::Json<BroadcastRequest>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        Some(_) => return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required")),
        None    => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    if body.message.trim().is_empty() {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Message is required"));
    }
    if body.channels.is_empty() {
        return HttpResponse::BadRequest().json(ErrorResponse::new("At least one channel required"));
    }

    let type_ = if body.type_.is_empty() { "admin_broadcast" } else { body.type_.as_str() };

    // Fetch target users
    let user_sql = match &body.target.tier {
        Some(tier) if !tier.is_empty() && tier != "all" => format!(
            "SELECT id FROM users WHERE is_banned = false AND tier_name::text = '{}'",
            tier.replace('\'', "''")
        ),
        _ => "SELECT id FROM users WHERE is_banned = false".to_string(),
    };

    let user_rows = match db.query_all(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres, user_sql,
    )).await {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("DB error fetching users for broadcast: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("DB error"));
        }
    };

    let user_ids: Vec<Uuid> = user_rows.iter()
        .filter_map(|r| r.try_get::<Uuid>("", "id").ok())
        .collect();

    if user_ids.is_empty() {
        return HttpResponse::Ok().json(json!({ "inserted": 0, "message": "No matching users" }));
    }

    let mut inserted = 0i64;
    let now = Utc::now();

    for channel in &body.channels {
        // Batch insert via VALUES list
        let values: Vec<String> = user_ids.iter().map(|uid| {
            let id = Uuid::new_v4();
            format!(
                "('{}', '{}', '{}', 'Уведомление', '{}', false, '{}', false, '{}')",
                id, uid, type_, body.message.replace('\'', "''"), channel, now.format("%Y-%m-%dT%H:%M:%S%.6fZ")
            )
        }).collect();

        let insert_sql = format!(
            "INSERT INTO notifications (id, user_id, notification_type, title, message, is_read, channel, external_sent, created_at) VALUES {}",
            values.join(", ")
        );

        match db.execute(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres, insert_sql,
        )).await {
            Ok(r) => inserted += r.rows_affected() as i64,
            Err(e) => {
                tracing::error!("DB error during broadcast insert (channel {}): {}", channel, e);
            }
        }
    }

    tracing::info!(
        "Admin {} broadcast: type={}, channels={:?}, users={}, inserted={}",
        claims.sub, type_, body.channels, user_ids.len(), inserted
    );

    // If email channel was included, trigger flush to send emails immediately
    if body.channels.iter().any(|ch| ch == "email" || ch == "telegram") {
        let flush_url = format!("{}/internal/commands", config.backend_internal_api_url);
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        match client.post(&flush_url)
            .header("Authorization", format!("Bearer {}", config.backend_internal_api_token))
            .json(&json!({
                "command_type": "flush_pending_notifications"
            }))
            .send()
            .await
        {
            Ok(resp) => {
                tracing::info!("Flush pending notifications triggered: status={}", resp.status());
            }
            Err(e) => {
                tracing::warn!("Failed to trigger flush_pending_notifications: {}", e);
            }
        }
    }

    HttpResponse::Ok().json(json!({
        "inserted": inserted,
        "users":    user_ids.len(),
        "channels": body.channels,
    }))
}

/// GET /admin-api/notification-templates
pub async fn list_notification_templates(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> HttpResponse {
    if let Some(claims) = req.extensions().get::<Claims>().cloned() {
        if !claims.has_admin_access() {
            return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
        }
    } else {
        return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized"));
    }

    let rows = db.query_all(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT id, event_type, channel, subject, body_template, is_active, created_at, updated_at
         FROM notification_templates
         ORDER BY event_type, channel".to_string(),
    )).await;

    match rows {
        Ok(rows) => {
            let templates: Vec<serde_json::Value> = rows.iter().map(|r| json!({
                "id":            r.try_get::<Uuid>("", "id").ok(),
                "event_type":    r.try_get::<String>("", "event_type").ok(),
                "channel":       r.try_get::<String>("", "channel").ok(),
                "subject":       r.try_get::<String>("", "subject").ok(),
                "body_template": r.try_get::<String>("", "body_template").ok(),
                "is_active":     r.try_get::<bool>("", "is_active").ok(),
                "created_at":    r.try_get::<chrono::DateTime<Utc>>("", "created_at").ok(),
                "updated_at":    r.try_get::<chrono::DateTime<Utc>>("", "updated_at").ok(),
            })).collect();
            HttpResponse::Ok().json(json!({ "templates": templates }))
        }
        Err(e) => {
            tracing::error!("DB error listing templates: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("DB error"))
        }
    }
}

/// PUT /admin-api/notification-templates/{id}
pub async fn update_notification_template(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<String>,
    body: web::Json<UpdateTemplateRequest>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        Some(_) => return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required")),
        None    => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    let id = match Uuid::parse_str(&path.into_inner()) {
        Ok(u) => u,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid template ID")),
    };

    let mut set_parts: Vec<String> = Vec::new();
    let mut params: Vec<sea_orm::Value> = Vec::new();
    let mut idx = 1usize;

    if let Some(ref s) = body.subject {
        set_parts.push(format!("subject = ${}", idx));
        params.push(s.clone().into());
        idx += 1;
    }
    if let Some(ref b) = body.body_template {
        set_parts.push(format!("body_template = ${}", idx));
        params.push(b.clone().into());
        idx += 1;
    }
    if let Some(active) = body.is_active {
        set_parts.push(format!("is_active = ${}", idx));
        params.push(active.into());
        idx += 1;
    }

    if set_parts.is_empty() {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Nothing to update"));
    }

    set_parts.push(format!("updated_at = ${}", idx));
    params.push(Utc::now().into());
    idx += 1;

    params.push(id.into());

    let sql = format!(
        "UPDATE notification_templates SET {} WHERE id = ${} RETURNING id, event_type, channel, subject, body_template, is_active, updated_at",
        set_parts.join(", "), idx
    );

    match db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres, &sql, params,
    )).await {
        Ok(Some(row)) => {
            tracing::info!("Admin {} updated template {}", claims.sub, id);
            HttpResponse::Ok().json(json!({
                "id":            row.try_get::<Uuid>("", "id").ok(),
                "event_type":    row.try_get::<String>("", "event_type").ok(),
                "channel":       row.try_get::<String>("", "channel").ok(),
                "subject":       row.try_get::<String>("", "subject").ok(),
                "body_template": row.try_get::<String>("", "body_template").ok(),
                "is_active":     row.try_get::<bool>("", "is_active").ok(),
                "updated_at":    row.try_get::<chrono::DateTime<Utc>>("", "updated_at").ok(),
            }))
        }
        Ok(None) => HttpResponse::NotFound().json(ErrorResponse::new("Template not found")),
        Err(e) => {
            tracing::error!("DB error updating template {}: {}", id, e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("DB error"))
        }
    }
}

/// GET /admin-api/notification-channels
/// Returns per-channel delivery stats (total sent, pending, last 24h).
pub async fn get_notification_channels(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> HttpResponse {
    if let Some(claims) = req.extensions().get::<Claims>().cloned() {
        if !claims.has_admin_access() {
            return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
        }
    } else {
        return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized"));
    }

    let sql = r#"
        SELECT
            channel,
            COUNT(*) as total,
            COUNT(*) FILTER (WHERE external_sent = true) as sent,
            COUNT(*) FILTER (WHERE external_sent = false AND channel != 'in_app') as pending,
            COUNT(*) FILTER (WHERE created_at > NOW() - INTERVAL '24 hours') as last_24h
        FROM notifications
        GROUP BY channel
        ORDER BY channel
    "#;

    match db.query_all(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres, sql.to_string(),
    )).await {
        Ok(rows) => {
            let stats: Vec<serde_json::Value> = rows.iter().map(|r| json!({
                "channel":  r.try_get::<String>("", "channel").ok(),
                "total":    r.try_get::<i64>("", "total").ok(),
                "sent":     r.try_get::<i64>("", "sent").ok(),
                "pending":  r.try_get::<i64>("", "pending").ok(),
                "last_24h": r.try_get::<i64>("", "last_24h").ok(),
            })).collect();
            HttpResponse::Ok().json(json!({ "channels": stats }))
        }
        Err(e) => {
            tracing::error!("DB error getting channel stats: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("DB error"))
        }
    }
}

/// POST /admin-api/notifications/test-send
/// Insert a single test notification for a specific user.
pub async fn test_send_notification(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    body: web::Json<TestSendRequest>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        Some(_) => return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required")),
        None    => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };

    let user_id = match Uuid::parse_str(&body.user_id) {
        Ok(u) => u,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid user_id")),
    };

    if body.message.trim().is_empty() {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Message required"));
    }

    let type_ = if body.type_.is_empty() { "admin_test" } else { body.type_.as_str() };
    let notification_id = Uuid::new_v4();
    let now = Utc::now();

    let sql = r#"
        INSERT INTO notifications (id, user_id, notification_type, title, message, is_read, channel, external_sent, created_at)
        VALUES ($1, $2, $3, 'Тест', $4, false, $5, false, $6)
        RETURNING id
    "#;

    match db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        sql,
        vec![notification_id.into(), user_id.into(), type_.to_string().into(), body.message.clone().into(), body.channel.clone().into(), now.into()],
    )).await {
        Ok(Some(_)) => {
            tracing::info!("Admin {} sent test notification to user {} via {}", claims.sub, user_id, body.channel);
            HttpResponse::Ok().json(json!({
                "id":      notification_id,
                "user_id": user_id,
                "channel": body.channel,
                "type":    type_,
            }))
        }
        Ok(None) => HttpResponse::InternalServerError().json(ErrorResponse::new("Insert failed")),
        Err(e) => {
            tracing::error!("DB error test-send: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("DB error"))
        }
    }
}
