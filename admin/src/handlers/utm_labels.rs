use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use sea_orm::{DatabaseConnection, ConnectionTrait, Statement};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::{ErrorResponse, Claims};

// ============ DTOs ============

#[derive(Debug, Serialize)]
pub struct UtmLabelResponse {
    pub id: String,
    pub source_pattern: String,
    pub channel_label: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateUtmLabelRequest {
    pub source_pattern: String,
    pub channel_label: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateUtmLabelRequest {
    pub source_pattern: Option<String>,
    pub channel_label: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
}

// ============ Handlers ============

/// GET /admin-api/utm-labels
pub async fn list_utm_labels(
    db: web::Data<DatabaseConnection>,
    _req: HttpRequest,
) -> HttpResponse {
    let result = db.query_all(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT id, source_pattern, channel_label, color, icon FROM utm_channel_labels ORDER BY channel_label, source_pattern".to_string(),
    )).await;

    match result {
        Ok(rows) => {
            let labels: Vec<UtmLabelResponse> = rows.iter().map(|row| {
                UtmLabelResponse {
                    id: row.try_get::<Uuid>("", "id").map(|u| u.to_string()).unwrap_or_default(),
                    source_pattern: row.try_get::<String>("", "source_pattern").unwrap_or_default(),
                    channel_label: row.try_get::<String>("", "channel_label").unwrap_or_default(),
                    color: row.try_get::<Option<String>>("", "color").ok().flatten(),
                    icon: row.try_get::<Option<String>>("", "icon").ok().flatten(),
                }
            }).collect();

            HttpResponse::Ok().json(serde_json::json!({
                "labels": labels,
                "total": labels.len()
            }))
        }
        Err(e) => {
            HttpResponse::InternalServerError().json(ErrorResponse::new(&format!("Failed to list UTM labels: {}", e)))
        }
    }
}

/// POST /admin-api/utm-labels
pub async fn create_utm_label(
    db: web::Data<DatabaseConnection>,
    body: web::Json<CreateUtmLabelRequest>,
    req: HttpRequest,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>() {
        Some(c) => c.clone(),
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("No auth claims")),
    };

    let id = Uuid::new_v4();

    let result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO utm_channel_labels (id, source_pattern, channel_label, color, icon) VALUES ($1, $2, $3, $4, $5)",
        vec![
            id.into(),
            body.source_pattern.clone().into(),
            body.channel_label.clone().into(),
            body.color.clone().into(),
            body.icon.clone().into(),
        ],
    )).await;

    match result {
        Ok(_) => {
            log::info!("Admin {} created UTM label: {} -> {}", claims.sub, body.source_pattern, body.channel_label);
            HttpResponse::Created().json(UtmLabelResponse {
                id: id.to_string(),
                source_pattern: body.source_pattern.clone(),
                channel_label: body.channel_label.clone(),
                color: body.color.clone(),
                icon: body.icon.clone(),
            })
        }
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("duplicate") || msg.contains("unique") {
                HttpResponse::Conflict().json(ErrorResponse::new(&format!("Source pattern '{}' already exists", body.source_pattern)))
            } else {
                HttpResponse::InternalServerError().json(ErrorResponse::new(&format!("Failed to create UTM label: {}", e)))
            }
        }
    }
}

/// PUT /admin-api/utm-labels/{id}
pub async fn update_utm_label(
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
    body: web::Json<UpdateUtmLabelRequest>,
    req: HttpRequest,
) -> HttpResponse {
    let label_id = path.into_inner();
    let claims = match req.extensions().get::<Claims>() {
        Some(c) => c.clone(),
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("No auth claims")),
    };

    let mut updates: Vec<String> = Vec::new();
    let mut params: Vec<sea_orm::Value> = vec![label_id.into()];

    if let Some(ref source_pattern) = body.source_pattern {
        updates.push(format!("source_pattern = ${}", params.len() + 1));
        params.push(source_pattern.clone().into());
    }
    if let Some(ref channel_label) = body.channel_label {
        updates.push(format!("channel_label = ${}", params.len() + 1));
        params.push(channel_label.clone().into());
    }
    if let Some(ref color) = body.color {
        updates.push(format!("color = ${}", params.len() + 1));
        params.push(color.clone().into());
    }
    if let Some(ref icon) = body.icon {
        updates.push(format!("icon = ${}", params.len() + 1));
        params.push(icon.clone().into());
    }

    if updates.is_empty() {
        return HttpResponse::BadRequest()
            .json(ErrorResponse::new("No fields to update"));
    }

    let sql = format!(
        "UPDATE utm_channel_labels SET {} WHERE id = $1 RETURNING id, source_pattern, channel_label, color, icon",
        updates.join(", ")
    );

    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        &sql,
        params,
    )).await;

    match result {
        Ok(Some(row)) => {
            let label = UtmLabelResponse {
                id: row.try_get::<Uuid>("", "id").map(|u| u.to_string()).unwrap_or_default(),
                source_pattern: row.try_get::<String>("", "source_pattern").unwrap_or_default(),
                channel_label: row.try_get::<String>("", "channel_label").unwrap_or_default(),
                color: row.try_get::<Option<String>>("", "color").ok().flatten(),
                icon: row.try_get::<Option<String>>("", "icon").ok().flatten(),
            };

            log::info!("Admin {} updated UTM label {}", claims.sub, label_id);
            HttpResponse::Ok().json(label)
        }
        Ok(None) => {
            HttpResponse::NotFound().json(ErrorResponse::new("UTM label not found"))
        }
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("duplicate") || msg.contains("unique") {
                HttpResponse::Conflict().json(ErrorResponse::new("Source pattern already exists"))
            } else {
                HttpResponse::InternalServerError().json(ErrorResponse::new(&format!("Failed to update UTM label: {}", e)))
            }
        }
    }
}

/// DELETE /admin-api/utm-labels/{id}
pub async fn delete_utm_label(
    db: web::Data<DatabaseConnection>,
    path: web::Path<Uuid>,
    req: HttpRequest,
) -> HttpResponse {
    let label_id = path.into_inner();
    let claims = match req.extensions().get::<Claims>() {
        Some(c) => c.clone(),
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("No auth claims")),
    };

    let result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "DELETE FROM utm_channel_labels WHERE id = $1",
        vec![label_id.into()],
    )).await;

    match result {
        Ok(res) => {
            if res.rows_affected() == 0 {
                HttpResponse::NotFound().json(ErrorResponse::new("UTM label not found"))
            } else {
                log::info!("Admin {} deleted UTM label {}", claims.sub, label_id);
                HttpResponse::Ok().json(serde_json::json!({
                    "success": true,
                    "message": "UTM label deleted"
                }))
            }
        }
        Err(e) => {
            HttpResponse::InternalServerError().json(ErrorResponse::new(&format!("Failed to delete UTM label: {}", e)))
        }
    }
}
