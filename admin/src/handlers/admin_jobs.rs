use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use actix_files::NamedFile;
use sea_orm::{DatabaseConnection, Statement, ConnectionTrait};
use uuid::Uuid;
use std::path::PathBuf;
use tracing::{info, error};

use crate::config::Config;
use crate::models::{Claims, ErrorResponse};
use crate::utils::rabbitmq::RabbitMQClient;

/// GET /admin-api/jobs
pub async fn list_all_jobs(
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

    let page: i64 = query.get("page").and_then(|s| s.parse().ok()).unwrap_or(1);
    let page_size: i64 = query.get("page_size").and_then(|s| s.parse().ok()).unwrap_or(20);
    let offset = (page - 1) * page_size;
    let status_filter = query.get("status");
    let search_query = query.get("search");

    let mut where_parts: Vec<String> = vec![];
    let mut params: Vec<sea_orm::Value> = vec![];
    let mut idx = 1usize;

    if let Some(status) = status_filter.filter(|s| *s != "all" && !s.is_empty()) {
        where_parts.push(format!("j.status::text = ${}", idx));
        params.push(status.clone().into());
        idx += 1;
    }
    if let Some(search) = search_query.filter(|s| !s.is_empty()) {
        where_parts.push(format!(
            "(j.video_name ILIKE ${idx} OR j.user_email ILIKE ${idx} OR u.email ILIKE ${idx})"
        ));
        params.push(format!("%{}%", search).into());
        idx += 1;
    }

    let where_sql = if where_parts.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_parts.join(" AND "))
    };

    let count_sql = format!(
        "SELECT COUNT(*) as total FROM jobs j LEFT JOIN users u ON u.id = j.user_id {}", where_sql
    );
    let total: i64 = match db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres, &count_sql, params.clone(),
    )).await {
        Ok(Some(row)) => row.try_get("", "total").unwrap_or(0),
        _ => 0,
    };

    let data_sql = format!(
        r#"SELECT
            j.id, j.status::text as status, j.video_path, j.output_path,
            j.video_name, j.user_email as job_user_email, j.template_name,
            j.error_message, j.processing_time_seconds, j.processing_time_ms,
            j.file_size_bytes, j.output_file_size_bytes, j.progress,
            j.created_at, j.updated_at, j.user_id, j.font_id,
            u.email as user_email, u.name as user_name
        FROM jobs j
        LEFT JOIN users u ON u.id = j.user_id
        {}
        ORDER BY j.created_at DESC
        LIMIT ${} OFFSET ${}"#,
        where_sql, idx, idx + 1
    );
    params.push(page_size.into());
    params.push(offset.into());

    match db.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres, &data_sql, params,
    )).await {
        Ok(rows) => {
            let jobs: Vec<serde_json::Value> = rows.iter().map(|row| {
                serde_json::json!({
                    "id": row.try_get::<Uuid>("", "id").ok(),
                    "status": row.try_get::<String>("", "status").ok(),
                    "video_path": row.try_get::<Option<String>>("", "video_path").ok(),
                    "output_path": row.try_get::<Option<String>>("", "output_path").ok().flatten(),
                    "video_name": row.try_get::<Option<String>>("", "video_name").ok().flatten(),
                    "user_email": row.try_get::<Option<String>>("", "user_email").ok()
                        .or_else(|| Some(row.try_get::<Option<String>>("", "job_user_email").ok().flatten())),
                    "template_name": row.try_get::<Option<String>>("", "template_name").ok().flatten(),
                    "error_message": row.try_get::<Option<String>>("", "error_message").ok().flatten(),
                    "processing_time_seconds": row.try_get::<Option<f32>>("", "processing_time_seconds").ok().flatten(),
                    "file_size_bytes": row.try_get::<Option<i64>>("", "file_size_bytes").ok().flatten(),
                    "output_file_size_bytes": row.try_get::<Option<i64>>("", "output_file_size_bytes").ok().flatten(),
                    "progress": row.try_get::<f32>("", "progress").ok(),
                    "created_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").ok(),
                    "updated_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "updated_at").ok(),
                    "user_id": row.try_get::<Option<Uuid>>("", "user_id").ok().flatten(),
                    "user_name": row.try_get::<Option<String>>("", "user_name").ok().flatten(),
                })
            }).collect();
            let pages = (total as f64 / page_size as f64).ceil() as i64;
            HttpResponse::Ok().json(serde_json::json!({ "jobs": jobs, "total": total, "page": page, "pages": pages }))
        }
        Err(e) => {
            error!("Failed to list jobs: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"))
        }
    }
}

/// GET /admin-api/jobs/{id}
pub async fn get_job_details(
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

    let job_id = path.into_inner();
    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"SELECT j.id, j.status::text as status, j.video_path, j.output_path,
                  j.video_name, j.user_email as job_user_email, j.template_name,
                  j.error_message, j.processing_time_seconds, j.file_size_bytes,
                  j.output_file_size_bytes, j.progress, j.created_at, j.updated_at,
                  j.user_id, u.email, u.name as user_name, u.tier_name::text as tier_name
           FROM jobs j LEFT JOIN users u ON u.id = j.user_id WHERE j.id = $1"#,
        vec![job_id.into()],
    )).await;

    match result {
        Ok(Some(row)) => {
            HttpResponse::Ok().json(serde_json::json!({
                "id": row.try_get::<Uuid>("", "id").ok(),
                "user_id": row.try_get::<Option<Uuid>>("", "user_id").ok().flatten(),
                "user_name": row.try_get::<String>("", "user_name").ok(),
                "email": row.try_get::<String>("", "email").ok(),
                "tier_name": row.try_get::<String>("", "tier_name").ok(),
                "status": row.try_get::<String>("", "status").ok(),
                "video_path": row.try_get::<String>("", "video_path").ok(),
                "video_name": row.try_get::<Option<String>>("", "video_name").ok().flatten(),
                "template_name": row.try_get::<Option<String>>("", "template_name").ok().flatten(),
                "output_path": row.try_get::<Option<String>>("", "output_path").ok().flatten(),
                "output_file_size_bytes": row.try_get::<Option<i64>>("", "output_file_size_bytes").ok().flatten(),
                "processing_time_seconds": row.try_get::<Option<f32>>("", "processing_time_seconds").ok().flatten(),
                "error_message": row.try_get::<Option<String>>("", "error_message").ok().flatten(),
                "progress": row.try_get::<f32>("", "progress").ok(),
                "created_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "created_at").ok(),
                "updated_at": row.try_get::<chrono::DateTime<chrono::Utc>>("", "updated_at").ok(),
            }))
        }
        Ok(None) => HttpResponse::NotFound().json(ErrorResponse::new("Job not found")),
        Err(e) => {
            error!("Failed to get job details: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"))
        }
    }
}

/// POST /admin-api/jobs/{id}/resend
pub async fn resend_job(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    rabbitmq: web::Data<RabbitMQClient>,
    path: web::Path<Uuid>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };
    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let job_id = path.into_inner();
    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"SELECT j.id, j.user_id, j.video_path, j.font_id, j.status::text as status,
                  j.subtitle_settings, u.tier_name::text as tier_name
           FROM jobs j LEFT JOIN users u ON u.id = j.user_id WHERE j.id = $1"#,
        vec![job_id.into()],
    )).await;

    let row = match result {
        Ok(Some(row)) => row,
        Ok(None) => return HttpResponse::NotFound().json(ErrorResponse::new("Job not found")),
        Err(e) => {
            error!("Failed to fetch job for resend: {}", e);
            return HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"));
        }
    };

    let video_path: String = row.try_get("", "video_path").unwrap_or_default();
    if video_path.is_empty() {
        return HttpResponse::Conflict().json(serde_json::json!({"error":"Исходное видео не найдено."}));
    }

    let user_id: Option<Uuid> = row.try_get("", "user_id").ok();
    let font_id: Option<Uuid> = row.try_get("", "font_id").ok();
    let tier_name: String = row.try_get("", "tier_name").unwrap_or_else(|_| "free".to_string());

    let routing_key = match tier_name.as_str() {
        "premium" => "premium", "business" => "business", "economy" => "economy", _ => "free",
    };
    let msg_priority: u8 = match routing_key {
        "premium" => 10, "business" => 7, "economy" => 4, _ => 1,
    };

    let job_message = serde_json::json!({
        "job_id": job_id.to_string(),
        "user_id": user_id.map(|u| u.to_string()),
        "video_path": video_path,
        "font_id": font_id.map(|f| f.to_string()),
    });
    let payload = serde_json::to_vec(&job_message).unwrap_or_default();

    let _ = db.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"UPDATE jobs SET status='pending', error_message=NULL,
           processing_time_seconds=NULL, output_path=NULL, output_file_size_bytes=NULL,
           progress=0.0, updated_at=NOW() WHERE id=$1"#,
        vec![job_id.into()],
    )).await;

    match rabbitmq.publish_job(&payload, routing_key, msg_priority).await {
        Ok(_) => {
            info!("Admin resent job {} to queue '{}'", job_id, routing_key);
            HttpResponse::Ok().json(serde_json::json!({"message":"Job resent","job_id":job_id.to_string(),"queue":routing_key}))
        }
        Err(e) => {
            error!("Failed to publish job: {}", e);
            let _ = db.execute(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "UPDATE jobs SET status='failed', error_message='Resend failed' WHERE id=$1",
                vec![job_id.into()],
            )).await;
            HttpResponse::ServiceUnavailable().json(ErrorResponse::new("Failed to publish job"))
        }
    }
}

/// DELETE /admin-api/jobs/{id}
pub async fn delete_job(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    path: web::Path<Uuid>,
) -> HttpResponse {
    let claims = match req.extensions().get::<Claims>().cloned() {
        Some(c) => c,
        None => return HttpResponse::Unauthorized().json(ErrorResponse::new("Unauthorized")),
    };
    if !claims.has_admin_access() {
        return HttpResponse::Forbidden().json(ErrorResponse::new("Admin access required"));
    }

    let job_id = path.into_inner();
    let job_result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT id, status::text as status, output_path FROM jobs WHERE id=$1",
        vec![job_id.into()],
    )).await;

    match job_result {
        Ok(Some(row)) => {
            let status: String = row.try_get("", "status").unwrap_or_default();
            if status == "processing" {
                return HttpResponse::Conflict().json(ErrorResponse::new("Cannot delete processing job"));
            }
            let output_path: Option<String> = row.try_get("", "output_path").ok();
            match db.execute(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres, "DELETE FROM jobs WHERE id=$1", vec![job_id.into()],
            )).await {
                Ok(res) if res.rows_affected() > 0 => {
                    if let Some(out_path) = output_path {
                        let fp = if out_path.starts_with('/') { PathBuf::from(&out_path) }
                                 else { PathBuf::from(&config.storage_path).join(&out_path) };
                        let _ = std::fs::remove_file(&fp);
                    }
                    info!("Admin deleted job {}", job_id);
                    HttpResponse::Ok().json(serde_json::json!({"message":"Job deleted","job_id":job_id.to_string()}))
                }
                _ => HttpResponse::NotFound().json(ErrorResponse::new("Job not found")),
            }
        }
        Ok(None) => HttpResponse::NotFound().json(ErrorResponse::new("Job not found")),
        Err(e) => {
            error!("Failed to delete job: {}", e);
            HttpResponse::InternalServerError().json(ErrorResponse::new("Database error"))
        }
    }
}

/// GET /admin-api/jobs/{id}/download/source
pub async fn download_job_source(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    path: web::Path<Uuid>,
) -> actix_web::Result<NamedFile> {
    let claims = req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    if !claims.has_admin_access() {
        return Err(actix_web::error::ErrorForbidden("Admin access required"));
    }
    let job_id = path.into_inner();
    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT video_path, video_name FROM jobs WHERE id=$1",
        vec![job_id.into()],
    )).await.map_err(|e| {
        error!("DB error: {}", e);
        actix_web::error::ErrorInternalServerError("Database error")
    })?;
    let row = result.ok_or_else(|| actix_web::error::ErrorNotFound("Job not found"))?;
    let source_path: String = row.try_get("", "video_path")
        .map_err(|_| actix_web::error::ErrorInternalServerError("Path unreadable"))?;
    let filename: String = row.try_get("", "video_name").unwrap_or_else(|_| "source_video".to_string());
    let fp = if source_path.starts_with('/') { PathBuf::from(&source_path) }
             else { PathBuf::from(&config.storage_path).join(&source_path) };
    if !fp.exists() { return Err(actix_web::error::ErrorNotFound("File not found")); }
    Ok(NamedFile::open(fp)?.set_content_disposition(actix_web::http::header::ContentDisposition {
        disposition: actix_web::http::header::DispositionType::Attachment,
        parameters: vec![actix_web::http::header::DispositionParam::Filename(filename)],
    }))
}

/// GET /admin-api/jobs/{id}/download/output
pub async fn download_job_output(
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
    config: web::Data<Config>,
    path: web::Path<Uuid>,
) -> actix_web::Result<NamedFile> {
    let claims = req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    if !claims.has_admin_access() {
        return Err(actix_web::error::ErrorForbidden("Admin access required"));
    }
    let job_id = path.into_inner();
    let result = db.query_one(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT status::text as status, output_path FROM jobs WHERE id=$1",
        vec![job_id.into()],
    )).await.map_err(|e| {
        error!("DB error: {}", e);
        actix_web::error::ErrorInternalServerError("Database error")
    })?;
    let row = result.ok_or_else(|| actix_web::error::ErrorNotFound("Job not found"))?;
    let status: String = row.try_get("", "status").unwrap_or_default();
    if status != "completed" {
        return Err(actix_web::error::ErrorBadRequest(format!("Job not completed ({})", status)));
    }
    let output_path: Option<String> = row.try_get("", "output_path").ok().flatten();
    let output_path = output_path.ok_or_else(|| actix_web::error::ErrorInternalServerError("No output"))?;
    let fp = if output_path.starts_with('/') { PathBuf::from(&output_path) }
             else { PathBuf::from(&config.storage_path).join(&output_path) };
    if !fp.exists() { return Err(actix_web::error::ErrorNotFound("File not found")); }
    let filename = fp.file_name().and_then(|n| n.to_str()).unwrap_or("output.mp4").to_string();
    Ok(NamedFile::open(fp)?.set_content_disposition(actix_web::http::header::ContentDisposition {
        disposition: actix_web::http::header::DispositionType::Attachment,
        parameters: vec![actix_web::http::header::DispositionParam::Filename(filename)],
    }))
}
