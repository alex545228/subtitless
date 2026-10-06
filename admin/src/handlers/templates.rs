use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use actix_multipart::Multipart;
use sea_orm::{DatabaseConnection, Statement, ConnectionTrait};
use tracing::{error, info};
use futures_util::stream::StreamExt;
use std::io::Write;
use uuid::Uuid;
use chrono::Utc;

use crate::models::{TemplateResponse, ErrorResponse, Claims};
use crate::config::Config;
use crate::utils::rabbitmq::RabbitMQClient;

pub async fn upload_template(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    rabbitmq: web::Data<RabbitMQClient>,
    mut payload: Multipart,
) -> HttpResponse {
    // Extract admin claims
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        _ => {
            return HttpResponse::Forbidden()
                .json(ErrorResponse::new("Admin access required"));
        }
    };

    info!("Template upload started by admin: {}", claims.sub);

    let template_id = Uuid::new_v4();
    let mut file_path = String::new();
    let mut name = String::new();
    let mut description: Option<String> = None;
    let mut format = "9:16".to_string();
    let mut category: Option<String> = None;
    let mut is_premium_only = false;
    let mut tokens_cost = 10.0;
    let mut file_size_bytes: i64 = 0;

    // Process multipart form data
    while let Some(item) = payload.next().await {
        let mut field = match item {
            Ok(field) => field,
            Err(e) => {
                error!("Failed to read multipart field: {}", e);
                return HttpResponse::BadRequest()
                    .json(ErrorResponse::new("Invalid multipart data"));
            }
        };

        let field_name = field.name().to_string();

        match field_name.as_str() {
            "name" => {
                let mut bytes = Vec::new();
                while let Some(chunk) = field.next().await {
                    bytes.extend_from_slice(&chunk.unwrap());
                }
                name = String::from_utf8_lossy(&bytes).to_string();
            }
            "description" => {
                let mut bytes = Vec::new();
                while let Some(chunk) = field.next().await {
                    bytes.extend_from_slice(&chunk.unwrap());
                }
                description = Some(String::from_utf8_lossy(&bytes).to_string());
            }
            "format" => {
                let mut bytes = Vec::new();
                while let Some(chunk) = field.next().await {
                    bytes.extend_from_slice(&chunk.unwrap());
                }
                format = String::from_utf8_lossy(&bytes).to_string();
            }
            "category" => {
                let mut bytes = Vec::new();
                while let Some(chunk) = field.next().await {
                    bytes.extend_from_slice(&chunk.unwrap());
                }
                category = Some(String::from_utf8_lossy(&bytes).to_string());
            }
            "is_premium_only" => {
                let mut bytes = Vec::new();
                while let Some(chunk) = field.next().await {
                    bytes.extend_from_slice(&chunk.unwrap());
                }
                let val = String::from_utf8_lossy(&bytes).to_string();
                is_premium_only = val == "true" || val == "1";
            }
            "tokens_cost" => {
                let mut bytes = Vec::new();
                while let Some(chunk) = field.next().await {
                    bytes.extend_from_slice(&chunk.unwrap());
                }
                let val = String::from_utf8_lossy(&bytes).to_string();
                tokens_cost = val.parse().unwrap_or(10.0);
            }
            "template" => {
                // Save template file
                let filename = field
                    .content_disposition()
                    .get_filename()
                    .unwrap_or("template.mp4")
                    .to_string();

                let ext = std::path::Path::new(&filename)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("mp4");

                let template_filename = format!("{}.{}", template_id, ext);
                file_path = format!("templates/{}", template_filename);
                
                let full_path = std::path::PathBuf::from(&config.storage_path)
                    .join(&file_path);

                // Create templates directory if it doesn't exist
                if let Some(parent) = full_path.parent() {
                    std::fs::create_dir_all(parent).ok();
                }

                let mut file = match std::fs::File::create(&full_path) {
                    Ok(f) => f,
                    Err(e) => {
                        error!("Failed to create template file: {}", e);
                        return HttpResponse::InternalServerError()
                            .json(ErrorResponse::new("Failed to save template file"));
                    }
                };

                while let Some(chunk) = field.next().await {
                    let data = match chunk {
                        Ok(data) => data,
                        Err(e) => {
                            error!("Failed to read chunk: {}", e);
                            return HttpResponse::InternalServerError()
                                .json(ErrorResponse::new("Failed to upload template"));
                        }
                    };
                    file_size_bytes += data.len() as i64;
                    if let Err(e) = file.write_all(&data) {
                        error!("Failed to write chunk: {}", e);
                        return HttpResponse::InternalServerError()
                            .json(ErrorResponse::new("Failed to save template"));
                    }
                }

                info!("Template file saved: {}", full_path.display());
            }
            _ => {}
        }
    }

    if name.is_empty() || file_path.is_empty() {
        return HttpResponse::BadRequest()
            .json(ErrorResponse::new("Missing required fields: name and template file"));
    }

    // Get video metadata using ffprobe
    let full_path = std::path::PathBuf::from(&config.storage_path).join(&file_path);
    let metadata = match get_video_metadata(&full_path) {
        Ok(meta) => meta,
        Err(e) => {
            error!("Failed to get video metadata: {}", e);
            // Clean up file
            std::fs::remove_file(&full_path).ok();
            return HttpResponse::BadRequest()
                .json(ErrorResponse::with_details("Invalid video file", e.to_string()));
        }
    };

    // Generate thumbnail
    let thumbnail_path = generate_thumbnail(&full_path, &template_id, &config.storage_path);

    let now = Utc::now();

    // Insert template into database with thumbnail
    let result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO templates (id, name, description, file_path, thumbnail_path, format, width, height, duration_seconds, file_size_bytes, fps, category, is_active, is_premium_only, usage_count, tokens_cost, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
        vec![
            template_id.into(),
            name.clone().into(),
            description.clone().into(),
            file_path.clone().into(),
            thumbnail_path.clone().into(),
            format.clone().into(),
            metadata.width.into(),
            metadata.height.into(),
            metadata.duration.into(),
            file_size_bytes.into(),
            metadata.fps.into(),
            category.clone().into(),
            true.into(),
            is_premium_only.into(),
            0.into(),
            tokens_cost.into(),
            now.into(),
            now.into(),
        ],
    )).await;

    if let Err(e) = result {
        error!("Failed to insert template: {}", e);
        // Clean up file
        std::fs::remove_file(&full_path).ok();
        return HttpResponse::InternalServerError()
            .json(ErrorResponse::new("Failed to create template"));
    }

    // Publish async preprocessing message to RabbitMQ → Worker → Core /preprocess
    let preprocess_msg = serde_json::json!({
        "template_id": template_id,
        "file_path": file_path,
        "format": format,
        "storage_path": config.storage_path
    });
    match serde_json::to_vec(&preprocess_msg) {
        Ok(payload) => {
            if let Err(e) = rabbitmq.publish_template_preprocess(&payload).await {
                error!("Failed to publish template preprocess message: {}. Template saved but not preprocessed.", e);
            } else {
                info!("Template preprocess message published for {}", template_id);
            }
        }
        Err(e) => {
            error!("Failed to serialize preprocess message: {}", e);
        }
    }

    info!("Template created successfully: {}", template_id);

    HttpResponse::Created().json(TemplateResponse {
        id: template_id,
        name,
        description,
        file_path,
        thumbnail_path: Some(thumbnail_path),
        format,
        width: metadata.width,
        height: metadata.height,
        duration_seconds: metadata.duration,
        file_size_bytes,
        fps: metadata.fps,
        category,
        is_active: true,
        is_premium_only,
        is_trial: false,
        usage_count: 0,
        tokens_cost,
        created_at: now,
        updated_at: now,
    })
}

struct VideoMetadata {
    width: i32,
    height: i32,
    duration: f64,
    fps: f64,
}

fn get_video_metadata(path: &std::path::Path) -> Result<VideoMetadata, Box<dyn std::error::Error>> {
    let output = std::process::Command::new("ffprobe")
        .args(&[
            "-v", "error",
            "-select_streams", "v:0",
            "-show_entries", "stream=width,height,r_frame_rate,duration",
            "-of", "default=noprint_wrappers=1",
            path.to_str().ok_or("Invalid path")?,
        ])
        .output()?;

    if !output.status.success() {
        return Err("ffprobe failed".into());
    }

    let stdout = String::from_utf8(output.stdout)?;
    let mut width = 0;
    let mut height = 0;
    let mut duration = 0.0;
    let mut fps = 30.0;

    for line in stdout.lines() {
        if line.starts_with("width=") {
            width = line.strip_prefix("width=").unwrap().parse()?;
        } else if line.starts_with("height=") {
            height = line.strip_prefix("height=").unwrap().parse()?;
        } else if line.starts_with("duration=") {
            duration = line.strip_prefix("duration=").unwrap().parse()?;
        } else if line.starts_with("r_frame_rate=") {
            let fps_str = line.strip_prefix("r_frame_rate=").unwrap();
            if let Some((num, den)) = fps_str.split_once('/') {
                let n: f64 = num.parse()?;
                let d: f64 = den.parse()?;
                fps = n / d;
            }
        }
    }

    Ok(VideoMetadata {
        width,
        height,
        duration,
        fps,
    })
}

/// DELETE /admin-api/templates/{id} - Delete template
pub async fn delete_template(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    template_id: web::Path<Uuid>,
) -> HttpResponse {
    // Extract admin claims
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        _ => {
            return HttpResponse::Forbidden()
                .json(ErrorResponse::new("Admin access required"));
        }
    };

    let template_id = template_id.into_inner();
    info!("Admin {} deleting template: {}", claims.sub, template_id);

    // Get template file path
    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT file_path, preprocessed_path FROM templates WHERE id = $1",
        vec![template_id.into()],
    )).await;

    let (file_path, preprocessed_path) = match result {
        Ok(Some(row)) => {
            let fp = row.try_get::<String>("", "file_path")
                .unwrap_or_default();
            let pp = row.try_get::<Option<String>>("", "preprocessed_path")
                .unwrap_or(None);
            (fp, pp)
        }
        Ok(None) => {
            return HttpResponse::NotFound()
                .json(ErrorResponse::new("Template not found"));
        }
        Err(e) => {
            error!("Failed to query template: {}", e);
            return HttpResponse::InternalServerError()
                .json(ErrorResponse::new("Database error"));
        }
    };

    // Delete template from database (cascade: remove referencing rows first)
    // 1. Nullify trial_videos references
    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE trial_videos SET template_id = NULL WHERE template_id = $1",
        vec![template_id.into()],
    )).await;

    // 2. Delete job_templates references
    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "DELETE FROM job_templates WHERE template_id = $1",
        vec![template_id.into()],
    )).await;

    // 3. Nullify jobs.template_id (partitioned table — FK without ON DELETE SET NULL)
    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE jobs SET template_id = NULL WHERE template_id = $1",
        vec![template_id.into()],
    )).await;

    // 4. Delete the template itself
    let delete_result = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "DELETE FROM templates WHERE id = $1",
        vec![template_id.into()],
    )).await;

    if let Err(e) = delete_result {
        error!("Failed to delete template from DB: {}", e);
        return HttpResponse::InternalServerError()
            .json(ErrorResponse::new("Failed to delete template"));
    }

    // Delete file from disk
    let full_path = std::path::PathBuf::from(&config.storage_path).join(&file_path);
    if full_path.exists() {
        if let Err(e) = std::fs::remove_file(&full_path) {
            error!("Failed to delete template file {}: {}", full_path.display(), e);
        } else {
            info!("Deleted template file: {}", full_path.display());
        }
    }

    // Delete preprocessed file if exists
    if let Some(ref pp) = preprocessed_path {
        let pp_full = std::path::PathBuf::from(&config.storage_path).join(pp);
        if pp_full.exists() {
            if let Err(e) = std::fs::remove_file(&pp_full) {
                error!("Failed to delete preprocessed file {}: {}", pp_full.display(), e);
            } else {
                info!("Deleted preprocessed file: {}", pp_full.display());
            }
        }
    }

    info!("Template deleted successfully: {}", template_id);

    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "message": "Template deleted successfully",
        "template_id": template_id
    }))
}

/// PATCH /admin-api/templates/{id} - Update template metadata
pub async fn update_template(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    template_id: web::Path<Uuid>,
    update_req: web::Json<UpdateTemplateRequest>,
) -> HttpResponse {
    // Extract admin claims
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        _ => {
            return HttpResponse::Forbidden()
                .json(ErrorResponse::new("Admin access required"));
        }
    };

    let template_id = template_id.into_inner();
    info!("Admin {} updating template: {}", claims.sub, template_id);

    // Build dynamic UPDATE statement
    let mut updates = vec![];
    let mut params: Vec<sea_orm::Value> = vec![template_id.into()];

    if let Some(name) = &update_req.name {
        updates.push(format!("name = ${}", params.len() + 1));
        params.push(name.clone().into());
    }

    if let Some(description) = &update_req.description {
        updates.push(format!("description = ${}", params.len() + 1));
        params.push(description.clone().into());
    }

    if let Some(format) = &update_req.format {
        updates.push(format!("format = ${}", params.len() + 1));
        params.push(format.clone().into());
    }

    if let Some(category) = &update_req.category {
        updates.push(format!("category = ${}", params.len() + 1));
        params.push(category.clone().into());
    }

    if let Some(is_premium_only) = update_req.is_premium_only {
        updates.push(format!("is_premium_only = ${}", params.len() + 1));
        params.push(is_premium_only.into());
    }

    if let Some(tokens_cost) = update_req.tokens_cost {
        updates.push(format!("tokens_cost = ${}", params.len() + 1));
        params.push(tokens_cost.into());
    }

    if let Some(is_active) = update_req.is_active {
        updates.push(format!("is_active = ${}", params.len() + 1));
        params.push(is_active.into());
    }

    if let Some(is_trial) = update_req.is_trial {
        updates.push(format!("is_trial = ${}", params.len() + 1));
        params.push(is_trial.into());
    }

    if updates.is_empty() {
        return HttpResponse::BadRequest()
            .json(ErrorResponse::new("No fields to update"));
    }

    // Add updated_at timestamp
    updates.push("updated_at = NOW()".to_string());

    let update_sql = format!(
        "UPDATE templates SET {} WHERE id = $1 RETURNING id, name, description, file_path, format, width, height, duration_seconds, file_size_bytes, fps, category, is_active, is_premium_only, is_trial, usage_count, tokens_cost::double precision as tokens_cost, created_at, updated_at",
        updates.join(", ")
    );

    // Execute update
    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        &update_sql,
        params,
    )).await;

    match result {
        Ok(Some(row)) => {
            
            let template = TemplateResponse {
                id: row.try_get::<Uuid>("", "id").unwrap(),
                name: row.try_get::<String>("", "name").unwrap(),
                description: row.try_get::<Option<String>>("", "description").unwrap(),
                file_path: row.try_get::<String>("", "file_path").unwrap(),
                thumbnail_path: None,
                format: row.try_get::<String>("", "format").unwrap(),
                width: row.try_get::<i32>("", "width").unwrap(),
                height: row.try_get::<i32>("", "height").unwrap(),
                duration_seconds: row.try_get::<f64>("", "duration_seconds").unwrap(),
                file_size_bytes: row.try_get::<i64>("", "file_size_bytes").unwrap(),
                fps: row.try_get::<f64>("", "fps").unwrap(),
                category: row.try_get::<Option<String>>("", "category").unwrap(),
                is_active: row.try_get::<bool>("", "is_active").unwrap(),
                is_premium_only: row.try_get::<bool>("", "is_premium_only").unwrap(),
                is_trial: row.try_get::<bool>("", "is_trial").unwrap(),
                usage_count: row.try_get::<i32>("", "usage_count").unwrap(),
                tokens_cost: row.try_get::<f64>("", "tokens_cost").unwrap(),
                created_at: row.try_get("", "created_at").unwrap(),
                updated_at: row.try_get("", "updated_at").unwrap(),
            };

            info!("Template updated successfully: {}", template_id);

            HttpResponse::Ok().json(serde_json::json!({
                "success": true,
                "template": template
            }))
        }
        Ok(None) => {
            HttpResponse::NotFound()
                .json(ErrorResponse::new("Template not found"))
        }
        Err(e) => {
            error!("Failed to update template: {}", e);
            HttpResponse::InternalServerError()
                .json(ErrorResponse::new("Failed to update template"))
        }
    }
}

use serde::{Deserialize, Serialize};

/// Deserializes an f64 that may arrive as a JSON string (e.g. Decimal "10.00") or number.
fn deserialize_optional_f64_lenient<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de;

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrNumber {
        Num(f64),
        Str(String),
    }

    let opt: Option<StringOrNumber> = Option::deserialize(deserializer)?;
    match opt {
        None => Ok(None),
        Some(StringOrNumber::Num(n)) => Ok(Some(n)),
        Some(StringOrNumber::Str(s)) => s
            .parse::<f64>()
            .map(Some)
            .map_err(|_| de::Error::custom(format!("invalid tokens_cost string: {s}"))),
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateTemplateRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub format: Option<String>,
    pub category: Option<String>,
    pub is_premium_only: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_optional_f64_lenient")]
    pub tokens_cost: Option<f64>,
    pub is_active: Option<bool>,
    pub is_trial: Option<bool>,
}

/// POST /admin-api/templates/{id}/preprocess - Trigger (re)preprocessing for an existing template
pub async fn reprocess_template(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    rabbitmq: web::Data<RabbitMQClient>,
    template_id: web::Path<Uuid>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) if c.has_admin_access() => c,
        _ => {
            return HttpResponse::Forbidden()
                .json(ErrorResponse::new("Admin access required"));
        }
    };

    let template_id = template_id.into_inner();
    info!("Admin {} triggering reprocess for template: {}", claims.sub, template_id);

    // Fetch template file_path and format from DB
    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT file_path, format FROM templates WHERE id = $1",
        vec![template_id.into()],
    )).await;

    let (file_path, format) = match result {
        Ok(Some(row)) => {
            let fp = row.try_get::<String>("", "file_path").unwrap_or_default();
            let fmt = row.try_get::<String>("", "format").unwrap_or_else(|_| "9:16".to_string());
            (fp, fmt)
        }
        Ok(None) => {
            return HttpResponse::NotFound()
                .json(ErrorResponse::new("Template not found"));
        }
        Err(e) => {
            error!("Failed to query template: {}", e);
            return HttpResponse::InternalServerError()
                .json(ErrorResponse::new("Database error"));
        }
    };

    // Reset preprocessing status
    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE templates SET is_preprocessed = FALSE, updated_at = NOW() WHERE id = $1",
        vec![template_id.into()],
    )).await;

    // Delete old preprocessed file if exists
    let old_preprocessed = format!("templates/preprocessed/{}.mp4", template_id);
    let old_pp_path = std::path::PathBuf::from(&config.storage_path).join(&old_preprocessed);
    if old_pp_path.exists() {
        let _ = std::fs::remove_file(&old_pp_path);
        info!("Removed old preprocessed file: {}", old_pp_path.display());
    }

    // Publish preprocessing message to RabbitMQ
    let preprocess_msg = serde_json::json!({
        "template_id": template_id,
        "file_path": file_path,
        "format": format,
        "storage_path": config.storage_path
    });

    match serde_json::to_vec(&preprocess_msg) {
        Ok(payload) => {
            if let Err(e) = rabbitmq.publish_template_preprocess(&payload).await {
                error!("Failed to publish reprocess message for {}: {}", template_id, e);
                return HttpResponse::InternalServerError()
                    .json(ErrorResponse::new("Failed to enqueue preprocessing"));
            }
        }
        Err(e) => {
            error!("Failed to serialize reprocess message: {}", e);
            return HttpResponse::InternalServerError()
                .json(ErrorResponse::new("Internal error"));
        }
    }

    info!("Reprocess enqueued for template {}", template_id);

    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "message": "Preprocessing enqueued",
        "template_id": template_id
    }))
}

/// Generate thumbnail from video file
fn generate_thumbnail(video_path: &std::path::Path, template_id: &Uuid, storage_path: &str) -> String {
    // Create thumbnails directory if it doesn't exist
    let thumbnails_dir = std::path::PathBuf::from(storage_path)
        .join("templates")
        .join("thumbnails");
    
    std::fs::create_dir_all(&thumbnails_dir).ok();

    // Generate thumbnail filename
    let thumbnail_filename = format!("{}.jpg", template_id);
    let thumbnail_relative_path = format!("templates/thumbnails/{}", thumbnail_filename);
    let thumbnail_full_path = thumbnails_dir.join(&thumbnail_filename);

    // Use ffmpeg to generate thumbnail (1 second into video)
    let output = std::process::Command::new("ffmpeg")
        .args(&[
            "-i", video_path.to_str().unwrap_or(""),
            "-ss", "00:00:01.000",
            "-vframes", "1",
            "-vf", "scale=320:-1",
            "-y", // Overwrite if exists
            thumbnail_full_path.to_str().unwrap_or(""),
        ])
        .output();

    match output {
        Ok(result) if result.status.success() => {
            info!("Thumbnail generated: {}", thumbnail_full_path.display());
            thumbnail_relative_path
        }
        Ok(result) => {
            let stderr = String::from_utf8_lossy(&result.stderr);
            error!("Failed to generate thumbnail: {}", stderr);
            thumbnail_relative_path // Return path anyway, will show placeholder
        }
        Err(e) => {
            error!("Failed to execute ffmpeg: {}", e);
            thumbnail_relative_path // Return path anyway
        }
    }
}
