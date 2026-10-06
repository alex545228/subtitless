use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use actix_multipart::Multipart;
use sea_orm::{DatabaseConnection, Statement, ConnectionTrait};
use tracing::{error, info};
use futures_util::stream::StreamExt;
use std::io::Write;
use uuid::Uuid;

use crate::models::{Claims, ErrorResponse};
use crate::config::Config;

/// List all fonts
pub async fn list_fonts(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        _ => return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required")),
    };

    info!("Admin {} listing fonts", claims.sub);

    let result = db.query_all(Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT id, name, file_path, font_family, font_style, font_weight, color, outline_color, outline_width, shadow_offset_x, shadow_offset_y, shadow_color, created_at, user_id FROM fonts ORDER BY created_at DESC".to_string(),
    )).await;

    match result {
        Ok(rows) => {
            let fonts: Vec<serde_json::Value> = rows.iter().map(|row| {
                use sea_orm::TryGetable;
                serde_json::json!({
                    "id": row.try_get::<Uuid>("", "id").ok(),
                    "name": row.try_get::<String>("", "name").ok(),
                    "file_path": row.try_get::<String>("", "file_path").ok(),
                    "font_family": row.try_get::<String>("", "font_family").ok(),
                    "font_style": row.try_get::<String>("", "font_style").ok(),
                    "font_weight": row.try_get::<i32>("", "font_weight").ok(),
                    "color": row.try_get::<String>("", "color").ok(),
                    "outline_color": row.try_get::<Option<String>>("", "outline_color").ok().flatten(),
                    "outline_width": row.try_get::<Option<f32>>("", "outline_width").ok().flatten(),
                    "shadow_offset_x": row.try_get::<Option<f32>>("", "shadow_offset_x").ok().flatten(),
                    "shadow_offset_y": row.try_get::<Option<f32>>("", "shadow_offset_y").ok().flatten(),
                    "shadow_color": row.try_get::<Option<String>>("", "shadow_color").ok().flatten(),
                    "created_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").ok().map(|d| d.to_rfc3339()),
                    "user_id": row.try_get::<Option<Uuid>>("", "user_id").ok().flatten(),
                })
            }).collect();

            HttpResponse::Ok().json(serde_json::json!({ "fonts": fonts, "total": fonts.len() }))
        }
        Err(e) => {
            error!("Failed to list fonts: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to list fonts"))
        }
    }
}

/// Upload a font
pub async fn upload_font(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    mut payload: Multipart,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        _ => return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required")),
    };

    info!("Admin {} uploading font", claims.sub);

    let font_id = Uuid::new_v4();
    let mut file_saved = false;
    let mut file_path = String::new();
    let mut name = String::new();
    let mut font_family = String::new();
    let mut font_style = "normal".to_string();
    let mut font_weight: i32 = 400;
    let mut color = "#FFFFFF".to_string();
    let mut outline_color: Option<String> = None;
    let mut outline_width: Option<f32> = None;

    while let Some(item) = payload.next().await {
        let mut field = match item {
            Ok(f) => f,
            Err(e) => {
                error!("Failed to read multipart field: {}", e);
                return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid multipart data"));
            }
        };

        let field_name = field.name().to_string();

        match field_name.as_str() {
            "font_file" => {
                let fonts_dir = format!("{}/fonts", config.storage_path);
                std::fs::create_dir_all(&fonts_dir).ok();

                let filename = field.content_disposition()
                    .get_filename()
                    .unwrap_or("font.ttf")
                    .to_string();

                let dest = format!("{}/{}-{}", fonts_dir, font_id, filename);
                let mut f = match std::fs::File::create(&dest) {
                    Ok(f) => f,
                    Err(e) => {
                        error!("Failed to create font file: {}", e);
                        return HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to save font file"));
                    }
                };

                while let Some(chunk) = field.next().await {
                    match chunk {
                        Ok(data) => { let _ = f.write_all(&data); }
                        Err(e) => {
                            error!("Failed to read chunk: {}", e);
                            return HttpResponse::BadRequest().json(ErrorResponse::new("Failed to read upload"));
                        }
                    }
                }

                file_path = dest;
                file_saved = true;
            }
            "font_config" => {
                // JSON config field
                let mut body = Vec::new();
                while let Some(chunk) = field.next().await {
                    if let Ok(data) = chunk { body.extend_from_slice(&data); }
                }
                if let Ok(config_str) = String::from_utf8(body) {
                    if let Ok(cfg) = serde_json::from_str::<serde_json::Value>(&config_str) {
                        if let Some(n) = cfg.get("name").and_then(|v| v.as_str()) { name = n.to_string(); }
                        if let Some(ff) = cfg.get("font_family").and_then(|v| v.as_str()) { font_family = ff.to_string(); }
                        if let Some(fs) = cfg.get("font_style").and_then(|v| v.as_str()) { font_style = fs.to_string(); }
                        if let Some(fw) = cfg.get("font_weight").and_then(|v| v.as_i64()) { font_weight = fw as i32; }
                        if let Some(c) = cfg.get("color").and_then(|v| v.as_str()) { color = c.to_string(); }
                        if let Some(oc) = cfg.get("outline_color").and_then(|v| v.as_str()) { outline_color = Some(oc.to_string()); }
                        if let Some(ow) = cfg.get("outline_width").and_then(|v| v.as_f64()) { outline_width = Some(ow as f32); }
                    }
                }
            }
            "name" => {
                let mut body = Vec::new();
                while let Some(chunk) = field.next().await {
                    if let Ok(data) = chunk { body.extend_from_slice(&data); }
                }
                if let Ok(s) = String::from_utf8(body) { name = s.trim().to_string(); }
            }
            "font_family" => {
                let mut body = Vec::new();
                while let Some(chunk) = field.next().await {
                    if let Ok(data) = chunk { body.extend_from_slice(&data); }
                }
                if let Ok(s) = String::from_utf8(body) { font_family = s.trim().to_string(); }
            }
            "font_style" => {
                let mut body = Vec::new();
                while let Some(chunk) = field.next().await {
                    if let Ok(data) = chunk { body.extend_from_slice(&data); }
                }
                if let Ok(s) = String::from_utf8(body) { font_style = s.trim().to_string(); }
            }
            "font_weight" => {
                let mut body = Vec::new();
                while let Some(chunk) = field.next().await {
                    if let Ok(data) = chunk { body.extend_from_slice(&data); }
                }
                if let Ok(s) = String::from_utf8(body) { font_weight = s.trim().parse().unwrap_or(400); }
            }
            "color" => {
                let mut body = Vec::new();
                while let Some(chunk) = field.next().await {
                    if let Ok(data) = chunk { body.extend_from_slice(&data); }
                }
                if let Ok(s) = String::from_utf8(body) { color = s.trim().to_string(); }
            }
            _ => {
                // Skip unknown fields
                while let Some(_) = field.next().await {}
            }
        }
    }

    if !file_saved {
        return HttpResponse::BadRequest().json(ErrorResponse::new("No font file provided"));
    }
    if name.is_empty() { name = font_family.clone(); }
    if font_family.is_empty() { font_family = name.clone(); }
    if name.is_empty() {
        return HttpResponse::BadRequest().json(ErrorResponse::new("Font name is required"));
    }

    let result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fonts (id, name, file_path, font_family, font_style, font_weight, color, outline_color, outline_width, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NOW())",
        vec![
            font_id.into(),
            name.clone().into(),
            file_path.into(),
            font_family.into(),
            font_style.into(),
            font_weight.into(),
            color.into(),
            outline_color.map(|s| sea_orm::Value::String(Some(Box::new(s)))).unwrap_or(sea_orm::Value::String(None)),
            outline_width.map(|w| sea_orm::Value::Float(Some(w))).unwrap_or(sea_orm::Value::Float(None)),
        ],
    )).await;

    match result {
        Ok(_) => {
            info!("Font '{}' uploaded with id {}", name, font_id);
            HttpResponse::Ok().json(serde_json::json!({
                "success": true,
                "id": font_id,
                "name": name,
            }))
        }
        Err(e) => {
            error!("Failed to insert font: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to save font"))
        }
    }
}

/// Delete a font
pub async fn delete_font(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    path: web::Path<String>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        _ => return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required")),
    };

    let font_id = path.into_inner();
    let font_uuid = match Uuid::parse_str(&font_id) {
        Ok(u) => u,
        Err(_) => return HttpResponse::BadRequest().json(ErrorResponse::new("Invalid font ID")),
    };

    info!("Admin {} deleting font {}", claims.sub, font_uuid);

    // Get file path first
    let file_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT file_path FROM fonts WHERE id = $1",
        vec![font_uuid.into()],
    )).await;

    if let Ok(Some(row)) = file_result {
        use sea_orm::TryGetable;
        if let Ok(path) = row.try_get::<String>("", "file_path") {
            let _ = std::fs::remove_file(&path);
        }
    }

    let result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "DELETE FROM fonts WHERE id = $1",
        vec![font_uuid.into()],
    )).await;

    match result {
        Ok(r) => {
            if r.rows_affected() > 0 {
                HttpResponse::Ok().json(serde_json::json!({"success": true}))
            } else {
                HttpResponse::NotFound().json(ErrorResponse::new("Font not found"))
            }
        }
        Err(e) => {
            error!("Failed to delete font: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Failed to delete font"))
        }
    }
}
