use actix_web::{web, HttpRequest, HttpResponse, Result};
use chrono::Utc;
use serde_json::json;
use sqlx::{PgPool, Row};
use uuid::Uuid;
use std::path::{Path, PathBuf};
use std::fs;
use std::time::SystemTime;
use std::process::Command;

use crate::models::{
    Claims, ArchiveFileRequest, RestoreFileRequest, ArchivedFileResponse,
    FileAccessHistoryResponse, CreateCleanupSettingRequest, UpdateCleanupSettingRequest,
    CleanupSettingsResponse, ArchiveStatsResponse, ArchivedFile,
    CleanupSettings,
};

// Helper function: Archive with FFmpeg CRF compression
async fn archive_with_crf(
    input_path: &Path,
    output_path: &Path,
    crf_value: i32,
) -> Result<i64, String> {
    // Validate CRF range
    let crf = crf_value.clamp(10, 40);
    
    tracing::info!("FFmpeg CRF compression (CRF={}): {:?} -> {:?}", crf, input_path, output_path);
    
    let output = Command::new("ffmpeg")
        .args(&[
            "-i", input_path.to_str().unwrap(),
            "-c:v", "libx264",          // H.264 codec
            "-crf", &crf.to_string(),   // Constant Rate Factor (10=best, 40=worst)
            "-preset", "medium",        // Encoding speed/compression tradeoff
            "-c:a", "aac",              // Audio codec
            "-b:a", "128k",             // Audio bitrate
            "-movflags", "+faststart",  // Optimize for streaming
            "-y",                        // Overwrite output
            output_path.to_str().unwrap()
        ])
        .output();
    
    match output {
        Ok(result) => {
            if result.status.success() {
                // Get compressed file size
                match fs::metadata(output_path) {
                    Ok(meta) => {
                        let compressed_size = meta.len() as i64;
                        Ok(compressed_size)
                    }
                    Err(e) => Err(format!("Failed to get compressed file size: {}", e))
                }
            } else {
                let stderr = String::from_utf8_lossy(&result.stderr);
                Err(format!("FFmpeg failed: {}", stderr))
            }
        }
        Err(e) => Err(format!("Failed to run FFmpeg: {}", e))
    }
}

// Helper function: Archive with gzip compression
async fn archive_with_gzip(
    input_path: &Path,
    output_path: &Path,
    compression_level: i32,
) -> Result<i64, String> {
    let level = compression_level.clamp(1, 9);
    
    tracing::info!("Gzip compression (level {}): {:?} -> {:?}", level, input_path, output_path);
    
    let output = Command::new("gzip")
        .args(&[
            &format!("-{}", level),
            "-c",
            input_path.to_str().unwrap()
        ])
        .stdout(std::process::Stdio::piped())
        .spawn();
    
    match output {
        Ok(mut child) => {
            if let Some(stdout) = child.stdout.take() {
                let mut archive_file = fs::File::create(output_path)
                    .map_err(|e| format!("Failed to create archive file: {}", e))?;
                
                std::io::copy(&mut std::io::BufReader::new(stdout), &mut archive_file)
                    .map_err(|e| format!("Failed to write compressed data: {}", e))?;
                
                drop(archive_file);
                
                match child.wait() {
                    Ok(status) if status.success() => {
                        match fs::metadata(output_path) {
                            Ok(meta) => Ok(meta.len() as i64),
                            Err(e) => Err(format!("Failed to get compressed file size: {}", e))
                        }
                    }
                    Ok(_) => Err("Gzip exited with error".to_string()),
                    Err(e) => Err(format!("Failed to wait for gzip: {}", e))
                }
            } else {
                Err("Failed to capture gzip stdout".to_string())
            }
        }
        Err(e) => Err(format!("Failed to spawn gzip: {}", e))
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Log file access event
async fn log_file_access(
    pool: &PgPool,
    file_id: Uuid,
    file_type: &str,
    file_path: &str,
    access_type: &str,
    user_id: Option<Uuid>,
    req: &HttpRequest,
) -> Result<(), sqlx::Error> {
    let ip_address = req
        .connection_info()
        .realip_remote_addr()
        .map(|s| s.to_string());
    
    let user_agent = req
        .headers()
        .get("user-agent")
        .and_then(|h| h.to_str().ok())
        .map(|s| s.to_string());

    sqlx::query(
        r#"
        INSERT INTO file_access_history 
        (file_id, file_type, file_path, access_type, user_id, ip_address, user_agent)
        VALUES ($1, $2, $3, $4::file_access_type, $5, $6, $7)
        "#
    )
    .bind(file_id)
    .bind(file_type)
    .bind(file_path)
    .bind(access_type)
    .bind(user_id)
    .bind(ip_address)
    .bind(user_agent)
    .execute(pool)
    .await?;

    Ok(())
}

/// Log admin action to admin_action_logs table for audit trail
async fn log_admin_action(
    pool: &PgPool,
    admin_id: Uuid,
    action_type: &str,
    resource_type: &str,
    resource_id: Option<Uuid>,
    details: serde_json::Value,
) {
    let _ = sqlx::query(
        r#"
        INSERT INTO admin_action_logs 
        (admin_id, action_type, target_resource_type, target_resource_id, details)
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(admin_id)
    .bind(action_type)
    .bind(resource_type)
    .bind(resource_id)
    .bind(details)
    .execute(pool)
    .await
    .map_err(|e| tracing::error!("Failed to log admin action: {}", e));
}

/// Get file path from database based on file_id and file_type.
/// For videos, prefers content_path (real dedup file) over file_path (virtual legacy path).
async fn get_file_path(
    pool: &PgPool,
    file_id: Uuid,
    file_type: &str,
) -> Result<Option<(String, Option<Uuid>)>, sqlx::Error> {
    match file_type {
        "video" => {
            let result = sqlx::query(
                "SELECT COALESCE(content_path, file_path) AS resolved_path, user_id FROM videos WHERE id = $1"
            )
            .bind(file_id)
            .fetch_optional(pool)
            .await?;
            
            Ok(result.map(|r| (r.get("resolved_path"), Some(r.get("user_id")))))
        }
        "output" => {
            let result = sqlx::query(
                "SELECT output_path, user_id FROM jobs WHERE id = $1 AND output_path IS NOT NULL"
            )
            .bind(file_id)
            .fetch_optional(pool)
            .await?;
            
            Ok(result.and_then(|r| {
                let output_path: Option<String> = r.get("output_path");
                let user_id: Uuid = r.get("user_id");
                output_path.map(|p| (p, Some(user_id)))
            }))
        }
        _ => Ok(None),
    }
}

// ============================================================================
// Archive Management Endpoints
// ============================================================================

/// Archive a file (video or job output)
/// POST /api/admin/archive
pub async fn archive_file(
    pool: web::Data<PgPool>,
    config: web::Data<crate::config::Config>,
    claims: web::ReqData<Claims>,
    req: HttpRequest,
    body: web::Json<ArchiveFileRequest>,
) -> Result<HttpResponse> {
    let storage = &config.storage_path;

    // Get original file path and user_id (relative to storage root)
    let file_info = get_file_path(pool.get_ref(), body.file_id, &body.file_type)
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let (relative_path, file_user_id) = match file_info {
        Some(info) => info,
        None => {
            return Ok(HttpResponse::NotFound().json(json!({
                "error": "File not found"
            })));
        }
    };

    // Resolve absolute path from storage root
    let original_path = format!("{}/{}", storage, relative_path);

    // Check if file exists
    if !Path::new(&original_path).exists() {
        return Ok(HttpResponse::NotFound().json(json!({
            "error": "File does not exist on disk",
            "path": relative_path
        })));
    }

    // Get file size
    let file_size = fs::metadata(&original_path)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?
        .len() as i64;

    // Generate archive path
    let archive_dir = format!("{}/archived", storage);
    fs::create_dir_all(&archive_dir)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;
    
    let archive_filename = format!(
        "{}_{}_{}",
        body.file_type,
        body.file_id,
        chrono::Utc::now().timestamp()
    );
    let archive_path = format!("{}/{}", archive_dir, archive_filename);

    // Copy file to archive location
    fs::copy(&original_path, &archive_path)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    // Calculate expiration date if specified
    let expires_at = body.expires_in_days.map(|days| {
        Utc::now() + chrono::Duration::days(days as i64)
    });

    // Insert archive record
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;

    let archived_row = sqlx::query(
        r#"
        INSERT INTO archived_files 
        (file_id, file_type, user_id, original_path, archive_path, file_size_bytes, 
         archived_by, archive_reason, compressed, expires_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
        RETURNING 
            id, file_id, file_type, user_id, original_path, archive_path, 
            file_size_bytes, archive_size_bytes, status, archived_by, archive_reason, compressed,
            compression_ratio, archived_at, restored_at, expires_at, metadata
        "#
    )
    .bind(body.file_id)
    .bind(&body.file_type)
    .bind(file_user_id)
    .bind(&original_path)
    .bind(&archive_path)
    .bind(file_size)
    .bind(Some(admin_id))
    .bind(body.reason.clone())
    .bind(body.compress.unwrap_or(false))
    .bind(expires_at)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let archived = ArchivedFile {
        id: archived_row.get("id"),
        file_id: archived_row.get("file_id"),
        file_type: archived_row.get("file_type"),
        user_id: archived_row.get("user_id"),
        original_path: archived_row.get("original_path"),
        archive_path: archived_row.get("archive_path"),
        file_size_bytes: archived_row.get("file_size_bytes"),
        archive_size_bytes: archived_row.get("archive_size_bytes"),
        status: archived_row.get("status"),
        archived_by: archived_row.get("archived_by"),
        archive_reason: archived_row.get("archive_reason"),
        compressed: archived_row.get("compressed"),
        compression_ratio: archived_row.get("compression_ratio"),
        archived_at: archived_row.get("archived_at"),
        restored_at: archived_row.get("restored_at"),
        expires_at: archived_row.get("expires_at"),
        metadata: archived_row.get("metadata"),
    };

    // Log access
    let _ = log_file_access(
        pool.get_ref(),
        body.file_id,
        &body.file_type,
        &original_path,
        "archive",
        Some(admin_id),
        &req,
    ).await;

    // Log admin action
    log_admin_action(
        pool.get_ref(),
        admin_id,
        "ARCHIVE_FILE",
        "STORAGE",
        Some(body.file_id),
        json!({
            "file_type": body.file_type,
            "original_path": original_path,
            "file_size_bytes": file_size,
            "reason": body.reason,
            "compressed": body.compress.unwrap_or(false),
        }),
    ).await;

    // Get admin username
    let admin_username = sqlx::query("SELECT username FROM users WHERE id = $1")
        .bind(admin_id)
        .fetch_optional(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?
        .map(|r| r.get::<String, _>("username"));

    // Get file owner username
    let owner_username = if let Some(uid) = file_user_id {
        sqlx::query("SELECT username FROM users WHERE id = $1")
            .bind(uid)
            .fetch_optional(pool.get_ref())
            .await
            .map_err(|e| actix_web::error::ErrorInternalServerError(e))?
            .map(|r| r.get::<String, _>("username"))
    } else {
        None
    };

    let response = ArchivedFileResponse {
        id: archived.id,
        file_id: archived.file_id,
        file_type: archived.file_type,
        user_id: archived.user_id,
        username: owner_username,
        original_path: archived.original_path,
        archive_path: archived.archive_path,
        file_size_bytes: archived.file_size_bytes,
        file_size_mb: archived.file_size_bytes as f64 / (1024.0 * 1024.0),
        archive_size_bytes: archived.archive_size_bytes,
        status: archived.status,
        archived_by: archived.archived_by,
        archived_by_username: admin_username,
        archive_reason: archived.archive_reason,
        compressed: archived.compressed,
        compression_ratio: archived.compression_ratio,
        archived_at: archived.archived_at,
        restored_at: archived.restored_at,
        expires_at: archived.expires_at,
        metadata: archived.metadata,
    };

    Ok(HttpResponse::Ok().json(response))
}

/// List archived files
/// GET /api/admin/archive?status=active&file_type=video&limit=50&offset=0
pub async fn list_archived_files(
    pool: web::Data<PgPool>,
    query: web::Query<serde_json::Value>,
) -> Result<HttpResponse> {
    let status = query.get("status").and_then(|v| v.as_str());
    let file_type = query.get("file_type").and_then(|v| v.as_str());
    let limit = query
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(50)
        .min(100) as i32;
    let offset = query
        .get("offset")
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;

    let mut query_str = String::from(
        r#"
        SELECT 
            af.id, af.file_id, af.file_type, af.user_id, af.original_path,
            af.archive_path, af.file_size_bytes, af.archive_size_bytes, af.status::text as status, af.archived_by,
            af.archive_reason, af.compressed, af.compression_ratio, af.archived_at,
            af.restored_at, af.expires_at, af.metadata,
            u.username as owner_username,
            admin.username as archived_by_username
        FROM archived_files af
        LEFT JOIN users u ON af.user_id = u.id
        LEFT JOIN users admin ON af.archived_by = admin.id
        WHERE 1=1
        "#,
    );

    let mut param_idx = 1;
    let mut binds: Vec<String> = Vec::new();

    if let Some(s) = status {
        query_str.push_str(&format!(" AND af.status = ${}::archive_status", param_idx));
        binds.push(s.to_string());
        param_idx += 1;
    }
    if let Some(ft) = file_type {
        query_str.push_str(&format!(" AND af.file_type = ${}", param_idx));
        binds.push(ft.to_string());
        param_idx += 1;
    }

    query_str.push_str(&format!(" ORDER BY af.archived_at DESC LIMIT ${} OFFSET ${}", param_idx, param_idx + 1));

    let mut q = sqlx::query(&query_str);
    for b in &binds {
        q = q.bind(b);
    }
    q = q.bind(limit).bind(offset);

    let records = q
        .fetch_all(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let files: Vec<ArchivedFileResponse> = records
        .iter()
        .map(|row| {
            let file_size_bytes: i64 = row.get("file_size_bytes");
            ArchivedFileResponse {
                id: row.get("id"),
                file_id: row.get("file_id"),
                file_type: row.get("file_type"),
                user_id: row.get("user_id"),
                username: row.get("owner_username"),
                original_path: row.get("original_path"),
                archive_path: row.get("archive_path"),
                file_size_bytes,
                file_size_mb: file_size_bytes as f64 / (1024.0 * 1024.0),
                archive_size_bytes: row.get("archive_size_bytes"),
                status: row.get("status"),
                archived_by: row.get("archived_by"),
                archived_by_username: row.get("archived_by_username"),
                archive_reason: row.get("archive_reason"),
                compressed: row.get("compressed"),
                compression_ratio: row.get("compression_ratio"),
                archived_at: row.get("archived_at"),
                restored_at: row.get("restored_at"),
                expires_at: row.get("expires_at"),
                metadata: row.get("metadata"),
            }
        })
        .collect();

    // Get total count
    let mut count_query = String::from("SELECT COUNT(*) FROM archived_files WHERE 1=1");
    let mut count_binds: Vec<String> = Vec::new();
    let mut count_idx = 1;
    if let Some(s) = status {
        count_query.push_str(&format!(" AND status = ${}::archive_status", count_idx));
        count_binds.push(s.to_string());
        count_idx += 1;
    }
    if let Some(ft) = file_type {
        count_query.push_str(&format!(" AND file_type = ${}", count_idx));
        count_binds.push(ft.to_string());
        let _ = count_idx; // suppress unused warning
    }

    let mut cq = sqlx::query_scalar(&count_query);
    for b in &count_binds {
        cq = cq.bind(b);
    }
    let total: i64 = cq
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    Ok(HttpResponse::Ok().json(json!({
        "files": files,
        "total": total,
        "limit": limit,
        "offset": offset
    })))
}

/// Restore archived file
/// POST /api/admin/archive/restore
pub async fn restore_archived_file(
    pool: web::Data<PgPool>,
    claims: web::ReqData<Claims>,
    req: HttpRequest,
    body: web::Json<RestoreFileRequest>,
) -> Result<HttpResponse> {
    // Get archive record
    let row = sqlx::query(
        r#"
        SELECT 
            id, file_id, file_type, user_id, original_path, archive_path, 
            file_size_bytes, archive_size_bytes, status::text as status, archived_by, archive_reason, compressed,
            compression_ratio, archived_at, restored_at, expires_at, metadata
        FROM archived_files
        WHERE id = $1
        "#
    )
    .bind(body.archive_id)
    .fetch_optional(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let archived = match row {
        Some(r) => ArchivedFile {
            id: r.get("id"),
            file_id: r.get("file_id"),
            file_type: r.get("file_type"),
            user_id: r.get("user_id"),
            original_path: r.get("original_path"),
            archive_path: r.get("archive_path"),
            file_size_bytes: r.get("file_size_bytes"),
            archive_size_bytes: r.get("archive_size_bytes"),
            status: r.get("status"),
            archived_by: r.get("archived_by"),
            archive_reason: r.get("archive_reason"),
            compressed: r.get("compressed"),
            compression_ratio: r.get("compression_ratio"),
            archived_at: r.get("archived_at"),
            restored_at: r.get("restored_at"),
            expires_at: r.get("expires_at"),
            metadata: r.get("metadata"),
        },
        None => {
            return Ok(HttpResponse::NotFound().json(json!({
                "error": "Archived file not found"
            })));
        }
    };

    if archived.status == "restored" {
        return Ok(HttpResponse::BadRequest().json(json!({
            "error": "File has already been restored"
        })));
    }

    // Check if archive file exists
    if !Path::new(&archived.archive_path).exists() {
        return Ok(HttpResponse::NotFound().json(json!({
            "error": "Archive file does not exist on disk"
        })));
    }

    // Restore file to original location
    if let Some(parent) = Path::new(&archived.original_path).parent() {
        fs::create_dir_all(parent)
            .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;
    }

    // If compressed, decompress with gunzip
    // Otherwise, simple copy
    if archived.compressed {
        tracing::info!("Decompressing (gunzip): {} -> {}", archived.archive_path, archived.original_path);
        
        let output = std::process::Command::new("gunzip")
            .args(&[
                "-c",  // Write to stdout
                &archived.archive_path
            ])
            .stdout(std::process::Stdio::piped())
            .spawn();
        
        match output {
            Ok(mut child) => {
                if let Some(stdout) = child.stdout.take() {
                    let mut restored_file = match fs::File::create(&archived.original_path) {
                        Ok(f) => f,
                        Err(e) => {
                            let _ = child.kill();
                            return Ok(HttpResponse::InternalServerError().json(json!({
                                "error": "Failed to create restored file",
                                "details": e.to_string()
                            })));
                        }
                    };
                    
                    match std::io::copy(&mut std::io::BufReader::new(stdout), &mut restored_file) {
                        Ok(_) => {
                            drop(restored_file);
                            
                            // Wait for gunzip to finish
                            match child.wait() {
                                Ok(status) if !status.success() => {
                                    let _ = fs::remove_file(&archived.original_path);
                                    return Ok(HttpResponse::InternalServerError().json(json!({
                                        "error": "gunzip decompression failed"
                                    })));
                                }
                                Err(e) => {
                                    let _ = fs::remove_file(&archived.original_path);
                                    return Ok(HttpResponse::InternalServerError().json(json!({
                                        "error": "Failed to wait for gunzip",
                                        "details": e.to_string()
                                    })));
                                }
                                _ => {}
                            }
                        }
                        Err(e) => {
                            let _ = child.kill();
                            return Ok(HttpResponse::InternalServerError().json(json!({
                                "error": "Failed to write decompressed data",
                                "details": e.to_string()
                            })));
                        }
                    }
                } else {
                    let _ = child.kill();
                    return Ok(HttpResponse::InternalServerError().json(json!({
                        "error": "Failed to get gunzip stdout"
                    })));
                }
            }
            Err(e) => {
                return Ok(HttpResponse::InternalServerError().json(json!({
                    "error": "Failed to run gunzip",
                    "details": e.to_string()
                })));
            }
        }
    } else {
        // Simple copy for non-compressed archives
        fs::copy(&archived.archive_path, &archived.original_path)
            .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;
    }

    // Verify restored file exists and check size
    let restored_metadata = fs::metadata(&archived.original_path)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;
    
    let restored_size = restored_metadata.len() as i64;
    
    // Always check against original file_size_bytes (should be restored to original)
    let expected_size = archived.file_size_bytes;
    
    if restored_size != expected_size {
        tracing::warn!(
            "Restored file size mismatch: expected {}, got {} (compressed={})",
            expected_size,
            restored_size,
            archived.compressed
        );
        return Ok(HttpResponse::InternalServerError().json(json!({
            "error": "Restored file size mismatch",
            "expected": expected_size,
            "actual": restored_size
        })));
    }

    // Delete archive file after successful restore
    match fs::remove_file(&archived.archive_path) {
        Ok(_) => {
            tracing::info!("Deleted archive file after restore: {}", archived.archive_path);
        }
        Err(e) => {
            tracing::warn!("Failed to delete archive file {}: {}", archived.archive_path, e);
            // Continue anyway - restore was successful
        }
    }

    // Update status
    sqlx::query(
        r#"
        UPDATE archived_files
        SET status = 'restored'::archive_status, restored_at = NOW()
        WHERE id = $1
        "#
    )
    .bind(body.archive_id)
    .execute(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    // Log access
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;
    
    let _ = log_file_access(
        pool.get_ref(),
        archived.file_id,
        &archived.file_type,
        &archived.original_path,
        "restore",
        Some(admin_id),
        &req,
    ).await;

    // Log admin action
    log_admin_action(
        pool.get_ref(),
        admin_id,
        "RESTORE_FILE",
        "STORAGE",
        Some(archived.file_id),
        json!({
            "file_type": archived.file_type,
            "original_path": archived.original_path,
            "archive_id": body.archive_id,
            "file_size_bytes": archived.file_size_bytes,
        }),
    ).await;

    Ok(HttpResponse::Ok().json(json!({
        "message": "File restored successfully",
        "archive_id": body.archive_id,
        "original_path": archived.original_path,
        "archive_deleted": true
    })))
}

/// Delete an archived file permanently
/// DELETE /api/admin/archive/{id}
pub async fn delete_archived_file(
    pool: web::Data<PgPool>,
    claims: web::ReqData<Claims>,
    req: HttpRequest,
    path: web::Path<Uuid>,
) -> Result<HttpResponse> {
    let archive_id = path.into_inner();
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;

    // Get archive record
    let row = sqlx::query(
        "SELECT id, file_id, file_type, original_path, archive_path, file_size_bytes FROM archived_files WHERE id = $1"
    )
    .bind(archive_id)
    .fetch_optional(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let row = match row {
        Some(r) => r,
        None => {
            return Ok(HttpResponse::NotFound().json(json!({
                "error": "Archived file not found"
            })));
        }
    };

    let file_id: Uuid = row.get("file_id");
    let file_type: String = row.get("file_type");
    let original_path: String = row.get("original_path");
    let archive_path: String = row.get("archive_path");
    let file_size_bytes: i64 = row.get("file_size_bytes");

    // Delete the archive file from disk
    let archive_deleted = match fs::remove_file(&archive_path) {
        Ok(_) => {
            tracing::info!("Deleted archive file: {}", archive_path);
            true
        }
        Err(e) => {
            tracing::warn!("Failed to delete archive file {}: {}", archive_path, e);
            false
        }
    };

    // Delete the database record
    sqlx::query("DELETE FROM archived_files WHERE id = $1")
        .bind(archive_id)
        .execute(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    // Log access
    let _ = log_file_access(
        pool.get_ref(),
        file_id,
        &file_type,
        &original_path,
        "delete",
        Some(admin_id),
        &req,
    ).await;

    // Log admin action
    log_admin_action(
        pool.get_ref(),
        admin_id,
        "DELETE_ARCHIVE",
        "STORAGE",
        Some(archive_id),
        json!({
            "file_id": file_id,
            "file_type": file_type,
            "archive_path": archive_path,
            "freed_bytes": file_size_bytes,
        }),
    ).await;

    tracing::info!("Admin {} permanently deleted archived file {} ({})", admin_id, archive_id, archive_path);

    Ok(HttpResponse::Ok().json(json!({
        "message": "Archived file deleted permanently",
        "archive_id": archive_id,
        "archive_path": archive_path,
        "file_deleted": archive_deleted,
        "freed_bytes": file_size_bytes
    })))
}

/// Bulk delete archived files older than N days
/// POST /api/admin/archive/purge
pub async fn purge_old_archives(
    pool: web::Data<PgPool>,
    claims: web::ReqData<Claims>,
    body: web::Json<serde_json::Value>,
) -> Result<HttpResponse> {
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;

    let days = body.get("days")
        .and_then(|v| v.as_i64())
        .unwrap_or(30) as i32;

    if days < 1 {
        return Ok(HttpResponse::BadRequest().json(json!({
            "error": "days must be >= 1"
        })));
    }

    // Find all archived files older than N days
    let old_files: Vec<(Uuid, String, i64)> = sqlx::query(
        "SELECT id, archive_path, COALESCE(archive_size_bytes, file_size_bytes) as size FROM archived_files WHERE archived_at < NOW() - ($1 || ' days')::interval AND status = 'active'"
    )
    .bind(days.to_string())
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?
    .iter()
    .map(|r| (r.get::<Uuid, _>("id"), r.get::<String, _>("archive_path"), r.get::<i64, _>("size")))
    .collect();

    let total_count = old_files.len();
    let mut deleted_count = 0i32;
    let mut freed_bytes: i64 = 0;
    let mut errors = 0i32;

    for (id, archive_path, size) in &old_files {
        // Delete file from disk
        match fs::remove_file(archive_path) {
            Ok(_) => {
                freed_bytes += size;
            }
            Err(e) => {
                tracing::warn!("Failed to delete archive {}: {}", archive_path, e);
                // Still remove from DB even if file is missing
            }
        }

        // Delete from DB
        match sqlx::query("DELETE FROM archived_files WHERE id = $1")
            .bind(id)
            .execute(pool.get_ref())
            .await
        {
            Ok(_) => deleted_count += 1,
            Err(e) => {
                tracing::error!("Failed to delete archive record {}: {}", id, e);
                errors += 1;
            }
        }
    }

    tracing::info!(
        "Admin {} purged archives older than {} days: {}/{} deleted, {} bytes freed, {} errors",
        admin_id, days, deleted_count, total_count, freed_bytes, errors
    );

    // Log admin action
    log_admin_action(
        pool.get_ref(),
        admin_id,
        "PURGE_ARCHIVES",
        "STORAGE",
        None,
        json!({
            "older_than_days": days,
            "total_found": total_count,
            "deleted": deleted_count,
            "freed_bytes": freed_bytes,
            "freed_mb": freed_bytes as f64 / (1024.0 * 1024.0),
            "errors": errors,
        }),
    ).await;

    Ok(HttpResponse::Ok().json(json!({
        "message": format!("Purged {} archived files older than {} days", deleted_count, days),
        "total_found": total_count,
        "deleted": deleted_count,
        "freed_bytes": freed_bytes,
        "freed_mb": freed_bytes as f64 / (1024.0 * 1024.0),
        "errors": errors
    })))
}

/// Get archive statistics
/// GET /api/admin/archive/stats
pub async fn get_archive_stats(pool: web::Data<PgPool>) -> Result<HttpResponse> {
    let stats_row = sqlx::query(
        r#"
        SELECT 
            COUNT(*) as total_files,
            CAST(COALESCE(SUM(file_size_bytes), 0) AS BIGINT) as total_size,
            COUNT(*) FILTER (WHERE compressed = true) as compressed_count,
            CAST(COALESCE(AVG(compression_ratio) FILTER (WHERE compression_ratio IS NOT NULL), 0) AS DOUBLE PRECISION) as avg_compression,
            COUNT(*) FILTER (WHERE expires_at IS NOT NULL AND expires_at < NOW()) as expired_count,
            COUNT(*) FILTER (WHERE status = 'active') as active_count,
            COUNT(*) FILTER (WHERE status = 'restored') as restored_count
        FROM archived_files
        "#
    )
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let total_size = stats_row.get::<i64, _>("total_size");
    
    let response = ArchiveStatsResponse {
        total_archived_files: stats_row.get::<i64, _>("total_files"),
        total_archived_size_bytes: total_size,
        total_archived_size_gb: total_size as f64 / (1024.0 * 1024.0 * 1024.0),
        compressed_files_count: stats_row.get::<i64, _>("compressed_count"),
        average_compression_ratio: stats_row.get::<f64, _>("avg_compression"),
        expired_files_count: stats_row.get::<i64, _>("expired_count"),
        active_files_count: stats_row.get::<i64, _>("active_count"),
        restored_files_count: stats_row.get::<i64, _>("restored_count"),
    };

    Ok(HttpResponse::Ok().json(response))
}

// ============================================================================
// File Access History Endpoints
// ============================================================================

/// Get file access history
/// GET /api/admin/files/history?file_id=xxx&file_type=video&access_type=download&limit=50&offset=0
pub async fn get_file_access_history(
    pool: web::Data<PgPool>,
    query: web::Query<serde_json::Value>,
) -> Result<HttpResponse> {
    let file_id = query.get("file_id").and_then(|v| v.as_str());
    let file_type = query.get("file_type").and_then(|v| v.as_str());
    let access_type = query.get("access_type").and_then(|v| v.as_str());
    let user_id = query.get("user_id").and_then(|v| v.as_str());
    let limit = query
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(50)
        .min(100) as i32;
    let offset = query
        .get("offset")
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32;

    let mut query_str = String::from(
        r#"
        SELECT 
            fah.id, fah.file_id, fah.file_type, fah.file_path, fah.access_type,
            fah.user_id, fah.ip_address, fah.user_agent, fah.details, fah.accessed_at,
            u.username
        FROM file_access_history fah
        LEFT JOIN users u ON fah.user_id = u.id
        WHERE 1=1
        "#,
    );

    let mut param_idx = 1;
    let mut binds: Vec<String> = Vec::new();

    if let Some(fid) = file_id {
        query_str.push_str(&format!(" AND fah.file_id = ${}", param_idx));
        binds.push(fid.to_string());
        param_idx += 1;
    }
    if let Some(ft) = file_type {
        query_str.push_str(&format!(" AND fah.file_type = ${}", param_idx));
        binds.push(ft.to_string());
        param_idx += 1;
    }
    if let Some(at) = access_type {
        query_str.push_str(&format!(" AND fah.access_type = ${}", param_idx));
        binds.push(at.to_string());
        param_idx += 1;
    }
    if let Some(uid) = user_id {
        query_str.push_str(&format!(" AND fah.user_id = ${}", param_idx));
        binds.push(uid.to_string());
        param_idx += 1;
    }

    query_str.push_str(&format!(" ORDER BY fah.accessed_at DESC LIMIT ${} OFFSET ${}", param_idx, param_idx + 1));

    let mut q = sqlx::query(&query_str);
    for b in &binds {
        q = q.bind(b);
    }
    q = q.bind(limit).bind(offset);

    let records = q
        .fetch_all(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let history: Vec<FileAccessHistoryResponse> = records
        .iter()
        .map(|row| FileAccessHistoryResponse {
            id: row.get("id"),
            file_id: row.get("file_id"),
            file_type: row.get("file_type"),
            file_path: row.get("file_path"),
            access_type: row.get("access_type"),
            user_id: row.get("user_id"),
            username: row.get("username"),
            ip_address: row.get("ip_address"),
            user_agent: row.get("user_agent"),
            details: row.get("details"),
            accessed_at: row.get("accessed_at"),
        })
        .collect();

    // Get total count
    let mut count_query = String::from("SELECT COUNT(*) FROM file_access_history WHERE 1=1");
    let mut count_binds: Vec<String> = Vec::new();
    let mut count_idx = 1;
    if let Some(fid) = file_id {
        count_query.push_str(&format!(" AND file_id = ${}", count_idx));
        count_binds.push(fid.to_string());
        count_idx += 1;
    }
    if let Some(ft) = file_type {
        count_query.push_str(&format!(" AND file_type = ${}", count_idx));
        count_binds.push(ft.to_string());
        count_idx += 1;
    }
    if let Some(at) = access_type {
        count_query.push_str(&format!(" AND access_type = ${}", count_idx));
        count_binds.push(at.to_string());
        count_idx += 1;
    }
    if let Some(uid) = user_id {
        count_query.push_str(&format!(" AND user_id = ${}", count_idx));
        count_binds.push(uid.to_string());
        let _ = count_idx;
    }

    let mut cq = sqlx::query_scalar(&count_query);
    for b in &count_binds {
        cq = cq.bind(b);
    }
    let total: i64 = cq
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    Ok(HttpResponse::Ok().json(json!({
        "history": history,
        "total": total,
        "limit": limit,
        "offset": offset
    })))
}

// ============================================================================
// Cleanup Settings Endpoints
// ============================================================================

/// List cleanup settings
/// GET /api/admin/cleanup-settings
pub async fn list_cleanup_settings(pool: web::Data<PgPool>) -> Result<HttpResponse> {
    let rows = sqlx::query(
        r#"
        SELECT 
            id, name, description, enabled, target_type, delete_after_days,
            archive_before_delete, schedule_enabled, schedule_cron, next_run_at,
            last_run_at, max_storage_bytes, keep_count, filters, total_runs,
            files_deleted_total, bytes_freed_total, created_at, updated_at
        FROM cleanup_settings
        ORDER BY created_at DESC
        "#
    )
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let settings: Vec<CleanupSettings> = rows.iter().map(|row| CleanupSettings {
        id: row.get("id"),
        name: row.get("name"),
        description: row.get("description"),
        enabled: row.get("enabled"),
        target_type: row.get("target_type"),
        delete_after_days: row.get("delete_after_days"),
        archive_before_delete: row.get("archive_before_delete"),
        schedule_enabled: row.get("schedule_enabled"),
        schedule_cron: row.get("schedule_cron"),
        next_run_at: row.get("next_run_at"),
        last_run_at: row.get("last_run_at"),
        max_storage_bytes: row.get("max_storage_bytes"),
        keep_count: row.get("keep_count"),
        filters: row.get("filters"),
        total_runs: row.get("total_runs"),
        files_deleted_total: row.get("files_deleted_total"),
        bytes_freed_total: row.get("bytes_freed_total"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }).collect();

    let response: Vec<CleanupSettingsResponse> = settings
        .into_iter()
        .map(CleanupSettingsResponse::from)
        .collect();

    Ok(HttpResponse::Ok().json(response))
}

/// Get cleanup setting by ID
/// GET /api/admin/cleanup-settings/{id}
pub async fn get_cleanup_setting(
    pool: web::Data<PgPool>,
    path: web::Path<Uuid>,
) -> Result<HttpResponse> {
    let setting_id = path.into_inner();

    let row = sqlx::query(
        r#"
        SELECT 
            id, name, description, enabled, target_type, delete_after_days,
            archive_before_delete, schedule_enabled, schedule_cron, next_run_at,
            last_run_at, max_storage_bytes, keep_count, filters, total_runs,
            files_deleted_total, bytes_freed_total, created_at, updated_at
        FROM cleanup_settings
        WHERE id = $1
        "#
    )
    .bind(setting_id)
    .fetch_optional(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    match row {
        Some(r) => {
            let setting = CleanupSettings {
                id: r.get("id"),
                name: r.get("name"),
                description: r.get("description"),
                enabled: r.get("enabled"),
                target_type: r.get("target_type"),
                delete_after_days: r.get("delete_after_days"),
                archive_before_delete: r.get("archive_before_delete"),
                schedule_enabled: r.get("schedule_enabled"),
                schedule_cron: r.get("schedule_cron"),
                next_run_at: r.get("next_run_at"),
                last_run_at: r.get("last_run_at"),
                max_storage_bytes: r.get("max_storage_bytes"),
                keep_count: r.get("keep_count"),
                filters: r.get("filters"),
                total_runs: r.get("total_runs"),
                files_deleted_total: r.get("files_deleted_total"),
                bytes_freed_total: r.get("bytes_freed_total"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            };
            Ok(HttpResponse::Ok().json(CleanupSettingsResponse::from(setting)))
        }
        None => Ok(HttpResponse::NotFound().json(json!({
            "error": "Cleanup setting not found"
        }))),
    }
}

/// Create cleanup setting
/// POST /api/admin/cleanup-settings
pub async fn create_cleanup_setting(
    pool: web::Data<PgPool>,
    claims: web::ReqData<Claims>,
    body: web::Json<CreateCleanupSettingRequest>,
) -> Result<HttpResponse> {
    // Validate target_type
    let valid_types = ["video", "output", "temp", "cache", "archived", "all"];
    if !valid_types.contains(&body.target_type.as_str()) {
        return Ok(HttpResponse::BadRequest().json(json!({
            "error": "Invalid target_type. Must be one of: video, output, temp, cache, archived, all"
        })));
    }

    let row = sqlx::query(
        r#"
        INSERT INTO cleanup_settings 
        (name, description, enabled, target_type, delete_after_days, archive_before_delete,
         schedule_enabled, schedule_cron, max_storage_bytes, keep_count, filters)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        RETURNING 
            id, name, description, enabled, target_type, delete_after_days,
            archive_before_delete, schedule_enabled, schedule_cron, next_run_at,
            last_run_at, max_storage_bytes, keep_count, filters, total_runs,
            files_deleted_total, bytes_freed_total, created_at, updated_at
        "#
    )
    .bind(&body.name)
    .bind(&body.description)
    .bind(body.enabled)
    .bind(&body.target_type)
    .bind(body.delete_after_days)
    .bind(body.archive_before_delete)
    .bind(body.schedule_enabled)
    .bind(&body.schedule_cron)
    .bind(body.max_storage_bytes)
    .bind(body.keep_count)
    .bind(&body.filters)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let setting = CleanupSettings {
        id: row.get("id"),
        name: row.get("name"),
        description: row.get("description"),
        enabled: row.get("enabled"),
        target_type: row.get("target_type"),
        delete_after_days: row.get("delete_after_days"),
        archive_before_delete: row.get("archive_before_delete"),
        schedule_enabled: row.get("schedule_enabled"),
        schedule_cron: row.get("schedule_cron"),
        next_run_at: row.get("next_run_at"),
        last_run_at: row.get("last_run_at"),
        max_storage_bytes: row.get("max_storage_bytes"),
        keep_count: row.get("keep_count"),
        filters: row.get("filters"),
        total_runs: row.get("total_runs"),
        files_deleted_total: row.get("files_deleted_total"),
        bytes_freed_total: row.get("bytes_freed_total"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    };

    // Log admin action
    if let Ok(admin_id) = Uuid::parse_str(&claims.sub) {
        log_admin_action(
            pool.get_ref(),
            admin_id,
            "CREATE_CLEANUP_RULE",
            "STORAGE",
            Some(setting.id),
            json!({
                "name": setting.name,
                "target_type": setting.target_type,
                "delete_after_days": setting.delete_after_days,
                "archive_before_delete": setting.archive_before_delete,
                "schedule_cron": setting.schedule_cron,
            }),
        ).await;
    }

    Ok(HttpResponse::Created().json(CleanupSettingsResponse::from(setting)))
}

/// Update cleanup setting
/// PATCH /api/admin/cleanup-settings/{id}
pub async fn update_cleanup_setting(
    pool: web::Data<PgPool>,
    claims: web::ReqData<Claims>,
    path: web::Path<Uuid>,
    body: web::Json<UpdateCleanupSettingRequest>,
) -> Result<HttpResponse> {
    let setting_id = path.into_inner();

    // Check if setting exists
    let existing = sqlx::query("SELECT id FROM cleanup_settings WHERE id = $1")
        .bind(setting_id)
        .fetch_optional(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    if existing.is_none() {
        return Ok(HttpResponse::NotFound().json(json!({
            "error": "Cleanup setting not found"
        })));
    }

    // Validate target_type if provided
    if let Some(ref tt) = body.target_type {
        let valid_types = ["video", "output", "temp", "cache", "archived", "all"];
        if !valid_types.contains(&tt.as_str()) {
            return Ok(HttpResponse::BadRequest().json(json!({
                "error": "Invalid target_type. Must be one of: video, output, temp, cache, archived, all"
            })));
        }
    }

    // Build dynamic UPDATE query using sqlx::QueryBuilder
    let mut set_clauses: Vec<String> = Vec::new();
    let mut param_idx = 1u32;

    // We'll collect all bind values and execute with raw SQL
    // Using serde_json::Value as intermediate to build bindings dynamically
    #[allow(dead_code)]
    struct Param {
        sql: String,
    }
    let mut params: Vec<Param> = Vec::new();

    macro_rules! add_field {
        ($field:expr, $col:expr) => {
            if $field.is_some() {
                set_clauses.push(format!("{} = ${}", $col, param_idx));
                params.push(Param { sql: format!("${}", param_idx) });
                param_idx += 1;
            }
        };
    }

    add_field!(body.name, "name");
    add_field!(body.description, "description");
    add_field!(body.enabled, "enabled");
    add_field!(body.target_type, "target_type");
    add_field!(body.delete_after_days, "delete_after_days");
    add_field!(body.archive_before_delete, "archive_before_delete");
    add_field!(body.schedule_enabled, "schedule_enabled");
    add_field!(body.schedule_cron, "schedule_cron");
    add_field!(body.max_storage_bytes, "max_storage_bytes");
    add_field!(body.keep_count, "keep_count");
    add_field!(body.filters, "filters");

    if set_clauses.is_empty() {
        return Ok(HttpResponse::BadRequest().json(json!({
            "error": "No fields to update"
        })));
    }

    let query_str = format!(
        "UPDATE cleanup_settings SET {}, updated_at = NOW() WHERE id = ${} RETURNING \
         id, name, description, enabled, target_type, delete_after_days, \
         archive_before_delete, schedule_enabled, schedule_cron, next_run_at, \
         last_run_at, max_storage_bytes, keep_count, filters, total_runs, \
         files_deleted_total, bytes_freed_total, created_at, updated_at",
        set_clauses.join(", "),
        param_idx
    );

    // Build the query with dynamic bindings
    let mut query = sqlx::query(&query_str);

    if let Some(ref v) = body.name { query = query.bind(v); }
    if let Some(ref v) = body.description { query = query.bind(v); }
    if let Some(v) = body.enabled { query = query.bind(v); }
    if let Some(ref v) = body.target_type { query = query.bind(v); }
    if let Some(v) = body.delete_after_days { query = query.bind(v); }
    if let Some(v) = body.archive_before_delete { query = query.bind(v); }
    if let Some(v) = body.schedule_enabled { query = query.bind(v); }
    if let Some(ref v) = body.schedule_cron { query = query.bind(v); }
    if let Some(v) = body.max_storage_bytes { query = query.bind(v); }
    if let Some(v) = body.keep_count { query = query.bind(v); }
    if let Some(ref v) = body.filters { query = query.bind(v); }

    query = query.bind(setting_id);

    let row = query
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let setting = CleanupSettings {
        id: row.get("id"),
        name: row.get("name"),
        description: row.get("description"),
        enabled: row.get("enabled"),
        target_type: row.get("target_type"),
        delete_after_days: row.get("delete_after_days"),
        archive_before_delete: row.get("archive_before_delete"),
        schedule_enabled: row.get("schedule_enabled"),
        schedule_cron: row.get("schedule_cron"),
        next_run_at: row.get("next_run_at"),
        last_run_at: row.get("last_run_at"),
        max_storage_bytes: row.get("max_storage_bytes"),
        keep_count: row.get("keep_count"),
        filters: row.get("filters"),
        total_runs: row.get("total_runs"),
        files_deleted_total: row.get("files_deleted_total"),
        bytes_freed_total: row.get("bytes_freed_total"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    };

    // Log admin action
    if let Ok(admin_id) = Uuid::parse_str(&claims.sub) {
        log_admin_action(
            pool.get_ref(),
            admin_id,
            "UPDATE_CLEANUP_RULE",
            "STORAGE",
            Some(setting_id),
            json!({
                "name": setting.name,
                "target_type": setting.target_type,
                "enabled": setting.enabled,
                "delete_after_days": setting.delete_after_days,
                "schedule_enabled": setting.schedule_enabled,
                "schedule_cron": setting.schedule_cron,
            }),
        ).await;
    }

    Ok(HttpResponse::Ok().json(CleanupSettingsResponse::from(setting)))
}

/// Delete cleanup setting
/// DELETE /api/admin/cleanup-settings/{id}
pub async fn delete_cleanup_setting(
    pool: web::Data<PgPool>,
    claims: web::ReqData<Claims>,
    path: web::Path<Uuid>,
) -> Result<HttpResponse> {
    let setting_id = path.into_inner();

    let result = sqlx::query("DELETE FROM cleanup_settings WHERE id = $1")
        .bind(setting_id)
        .execute(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    if result.rows_affected() == 0 {
        return Ok(HttpResponse::NotFound().json(json!({
            "error": "Cleanup setting not found"
        })));
    }

    // Log admin action
    if let Ok(admin_id) = Uuid::parse_str(&claims.sub) {
        log_admin_action(
            pool.get_ref(),
            admin_id,
            "DELETE_CLEANUP_RULE",
            "STORAGE",
            Some(setting_id),
            json!({
                "setting_id": setting_id,
            }),
        ).await;
    }

    Ok(HttpResponse::Ok().json(json!({
        "message": "Cleanup setting deleted successfully"
    })))
}
// ============================================================================
// Cache Archive Operations (Sharding-Aware)
// ============================================================================

/// Archive old cached videos by scanning sharded cache structure
/// POST /api/admin/archive/cache
/// Body: {
///   "older_than_days": 30,  // Archive files older than N days
///   "dry_run": false,       // If true, only count files without archiving
///   "compress": true,       // If true, use gzip compression
///   "compression_level": 6  // Gzip compression level 1-9 (default 6)
/// }
pub async fn archive_cache_videos(
    pool: web::Data<PgPool>,
    config: web::Data<crate::config::Config>,
    claims: web::ReqData<Claims>,
    req: HttpRequest,
    body: web::Json<serde_json::Value>,
) -> Result<HttpResponse> {
    let storage = &config.storage_path;
    let older_than_days = body
        .get("older_than_days")
        .and_then(|v| v.as_i64())
        .unwrap_or(30) as i32;
    
    let dry_run = body
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    
    // Compression method: "gzip" or "crf"
    let compression_method = body
        .get("compression_method")
        .and_then(|v| v.as_str())
        .unwrap_or("gzip");
    
    let use_crf = compression_method == "crf";
    
    // CRF value for FFmpeg (10-40, lower = better quality)
    let crf_value = body
        .get("crf_value")
        .and_then(|v| v.as_i64())
        .unwrap_or(23)
        .clamp(10, 40) as i32;
    
    // Gzip compression level (1-9)
    let compression_level = body
        .get("compression_level")
        .and_then(|v| v.as_i64())
        .unwrap_or(6)
        .clamp(1, 9) as i32;

    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;

    // Calculate cutoff date
    let cutoff_date = Utc::now() - chrono::Duration::days(older_than_days as i64);

    // Scan cache directory with sharded structure: {storage}/cache/{XX}/{YY}/
    let cache_root = PathBuf::from(format!("{}/cache", storage));
    
    if !cache_root.exists() {
        return Ok(HttpResponse::Ok().json(json!({
            "message": "Cache directory does not exist",
            "files_found": 0,
            "files_archived": 0
        })));
    }

    let mut files_found = 0;
    let mut files_archived = 0;
    let mut total_size_bytes: i64 = 0;
    let mut archived_size_bytes: i64 = 0;

    // Scan first-level shards (00-FF)
    for level1_entry in fs::read_dir(&cache_root)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))? {
        
        let level1_entry = match level1_entry {
            Ok(e) => e,
            Err(_) => continue,
        };

        if !level1_entry.path().is_dir() {
            continue;
        }

        // Scan second-level shards (00-FF)
        for level2_entry in fs::read_dir(level1_entry.path())
            .map_err(|e| actix_web::error::ErrorInternalServerError(e))? {
            
            let level2_entry = match level2_entry {
                Ok(e) => e,
                Err(_) => continue,
            };

            if !level2_entry.path().is_dir() {
                continue;
            }

            // Scan video files in shard directory
            for file_entry in fs::read_dir(level2_entry.path())
                .map_err(|e| actix_web::error::ErrorInternalServerError(e))? {
                
                let file_entry = match file_entry {
                    Ok(e) => e,
                    Err(_) => continue,
                };

                let file_path = file_entry.path();
                
                // Check if it's an mp4 file
                if !file_path.is_file() || file_path.extension().and_then(|s| s.to_str()) != Some("mp4") {
                    continue;
                }

                // Get file metadata
                let metadata = match fs::metadata(&file_path) {
                    Ok(m) => m,
                    Err(_) => continue,
                };

                let modified = match metadata.modified() {
                    Ok(m) => m,
                    Err(_) => continue,
                };

                let modified_datetime = chrono::DateTime::<Utc>::from(
                    modified.duration_since(SystemTime::UNIX_EPOCH)
                        .map(|d| SystemTime::UNIX_EPOCH + d)
                        .unwrap_or(SystemTime::now())
                );

                // Check if file is older than cutoff
                if modified_datetime > cutoff_date {
                    continue;
                }

                files_found += 1;
                total_size_bytes += metadata.len() as i64;

                if dry_run {
                    continue;
                }

                // Archive this file
                let file_size = metadata.len() as i64;
                let original_path = file_path.to_string_lossy().to_string();

                // Generate archive path
                let archive_dir = PathBuf::from(format!("{}/archived/cache", storage));
                fs::create_dir_all(&archive_dir)
                    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;
                
                // Generate archive filename: insert timestamp before extension
                let original_name = file_entry.file_name().to_string_lossy().to_string();
                let archive_filename = if let Some(dot_pos) = original_name.rfind('.') {
                    // Add appropriate extension based on compression method
                    let extension = if use_crf {
                        "mp4"  // CRF produces mp4
                    } else {
                        "mp4.gz"  // Gzip adds .gz
                    };
                    
                    format!(
                        "{}_{}.{}",
                        &original_name[..dot_pos],
                        chrono::Utc::now().timestamp(),
                        extension
                    )
                } else {
                    // No extension: append timestamp
                    let base = format!("{}_{}", original_name, chrono::Utc::now().timestamp());
                    if use_crf {
                        format!("{}.mp4", base)
                    } else {
                        format!("{}.gz", base)
                    }
                };
                let archive_path = archive_dir.join(&archive_filename);

                // Track archive size separately from original size
                let actual_archive_size: i64;

                // Compress with chosen method
                if use_crf {
                    // Use FFmpeg CRF compression
                    match archive_with_crf(&file_path, &archive_path, crf_value).await {
                        Ok(compressed_size) => {
                            let compression_ratio = (compressed_size as f64 / file_size as f64) * 100.0;
                            tracing::info!("CRF compressed (CRF={}): {} -> {} bytes ({:.1}%)", 
                                crf_value, file_size, compressed_size, compression_ratio);
                            actual_archive_size = compressed_size;
                            archived_size_bytes += compressed_size;
                        }
                        Err(e) => {
                            tracing::warn!("Failed to CRF compress {:?}: {}", file_path, e);
                            continue;
                        }
                    }
                } else {
                    // Use gzip compression
                    match archive_with_gzip(&file_path, &archive_path, compression_level).await {
                        Ok(compressed_size) => {
                            let compression_ratio = (compressed_size as f64 / file_size as f64) * 100.0;
                            tracing::info!("Gzip compressed (level {}): {} -> {} bytes ({:.1}%)", 
                                compression_level, file_size, compressed_size, compression_ratio);
                            actual_archive_size = compressed_size;
                            archived_size_bytes += compressed_size;
                        }
                        Err(e) => {
                            tracing::warn!("Failed to gzip compress {:?}: {}", file_path, e);
                            continue;
                        }
                    }
                }

                // Insert archive record
                let archive_id = Uuid::new_v4();
                match sqlx::query(
                    r#"
                    INSERT INTO archived_files 
                    (id, file_id, file_type, user_id, original_path, archive_path, file_size_bytes, archive_size_bytes, archived_by, archive_reason, compressed, status)
                    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'active')
                    "#
                )
                .bind(archive_id)
                .bind(archive_id) // Use archive_id as file_id for cache files
                .bind("cache")
                .bind(Option::<Uuid>::None) // No user_id for cache files
                .bind(&original_path)
                .bind(archive_path.to_string_lossy().to_string())
                .bind(file_size) // Original size
                .bind(actual_archive_size) // Archive size (may be compressed)
                .bind(Some(admin_id))
                .bind(format!("Auto-archived: older than {} days", older_than_days))
                .bind(true) // Always compressed (either CRF or gzip)
                .execute(pool.get_ref())
                .await {
                    Ok(_) => {
                        files_archived += 1;
                        
                        // Delete original file after successful archiving
                        match fs::remove_file(&file_path) {
                            Ok(_) => {
                                tracing::info!("Deleted original file after archiving: {:?}", file_path);
                            }
                            Err(e) => {
                                tracing::warn!("Failed to delete original file {:?}: {}", file_path, e);
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!("Failed to insert archive record for {:?}: {}", file_path, e);
                        // Delete the copied file since DB insert failed
                        let _ = fs::remove_file(&archive_path);
                        continue;
                    }
                }

                // Log access
                let _ = log_file_access(
                    pool.get_ref(),
                    archive_id,
                    "cache",
                    &original_path,
                    "archive",
                    Some(admin_id),
                    &req,
                ).await;
            }
        }
    }
    
    // Cleanup empty shard directories after archiving
    for level1_entry in fs::read_dir(&cache_root)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))? {
        
        let level1_entry = match level1_entry {
            Ok(e) => e,
            Err(_) => continue,
        };

        if !level1_entry.path().is_dir() {
            continue;
        }

        for level2_entry in fs::read_dir(level1_entry.path())
            .map_err(|e| actix_web::error::ErrorInternalServerError(e))? {
            
            let level2_entry = match level2_entry {
                Ok(e) => e,
                Err(_) => continue,
            };

            if !level2_entry.path().is_dir() {
                continue;
            }
            
            // Check if directory is empty
            let is_empty = fs::read_dir(level2_entry.path())
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            
            if is_empty {
                let _ = fs::remove_dir(level2_entry.path());
                tracing::info!("Removed empty shard directory: {:?}", level2_entry.path());
            }
        }
        
        // Check if level1 directory is empty
        let is_empty = fs::read_dir(level1_entry.path())
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        
        if is_empty {
            let _ = fs::remove_dir(level1_entry.path());
            tracing::info!("Removed empty level1 directory: {:?}", level1_entry.path());
        }
    }

    // Log admin action (skip for dry runs)
    if !dry_run {
        log_admin_action(
            pool.get_ref(),
            admin_id,
            "ARCHIVE_CACHE",
            "STORAGE",
            None,
            json!({
                "older_than_days": older_than_days,
                "files_found": files_found,
                "files_archived": files_archived,
                "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
                "archived_size_mb": archived_size_bytes as f64 / (1024.0 * 1024.0),
                "compression_method": if use_crf { "crf" } else { "gzip" },
            }),
        ).await;
    }

    Ok(HttpResponse::Ok().json(json!({
        "message": if dry_run { "Dry run completed" } else { "Cache archiving completed" },
        "dry_run": dry_run,
        "cutoff_date": cutoff_date.to_rfc3339(),
        "older_than_days": older_than_days,
        "files_found": files_found,
        "files_archived": files_archived,
        "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
        "archived_size_mb": archived_size_bytes as f64 / (1024.0 * 1024.0),
        "compression_method": if use_crf { "crf" } else { "gzip" },
        "compression_level": if use_crf { crf_value } else { compression_level }
    })))
}
// ============================================================================
// Disk Usage / Storage Overview
// ============================================================================

/// Helper: recursively calculate directory size
fn dir_size(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    let mut total: u64 = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += dir_size(&p);
            } else if let Ok(m) = p.metadata() {
                total += m.len();
            }
        }
    }
    total
}

/// Helper: count files recursively
fn dir_file_count(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    let mut count: u64 = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                count += dir_file_count(&p);
            } else {
                count += 1;
            }
        }
    }
    count
}

/// GET /admin-api/archive/disk-usage — Storage breakdown by category
pub async fn get_disk_usage(
    pool: web::Data<PgPool>,
    config: web::Data<crate::config::Config>,
    _claims: web::ReqData<Claims>,
) -> Result<HttpResponse> {
    let storage = &config.storage_path;

    let dirs = ["cache", "content", "temp", "templates", "archived", "thumbnails", "trial_output", "trial_temp"];
    let mut categories = serde_json::Map::new();
    let mut total_bytes: u64 = 0;

    for dir_name in &dirs {
        let dir_path = PathBuf::from(format!("{}/{}", storage, dir_name));
        let size = dir_size(&dir_path);
        let files = dir_file_count(&dir_path);
        total_bytes += size;
        categories.insert(dir_name.to_string(), json!({
            "size_bytes": size,
            "size_mb": size as f64 / (1024.0 * 1024.0),
            "file_count": files,
        }));
    }

    // DB counts
    let video_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM videos")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    let job_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE output_path IS NOT NULL")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    let archived_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM archived_files WHERE status = 'active'")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    Ok(HttpResponse::Ok().json(json!({
        "categories": categories,
        "total_bytes": total_bytes,
        "total_mb": total_bytes as f64 / (1024.0 * 1024.0),
        "total_gb": total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        "db_counts": {
            "videos": video_count,
            "job_outputs": job_count,
            "archived_active": archived_count,
        }
    })))
}

// ============================================================================
// Bulk Archive: User Videos
// ============================================================================

/// Archive user-uploaded videos
/// POST /api/admin/archive/videos
/// Body: { "older_than_days": 90, "dry_run": true, "user_id": "optional-uuid",
///         "compression_method": "gzip"|"crf", "compression_level": 6, "crf_value": 23 }
pub async fn archive_user_videos(
    pool: web::Data<PgPool>,
    config: web::Data<crate::config::Config>,
    claims: web::ReqData<Claims>,
    req: HttpRequest,
    body: web::Json<serde_json::Value>,
) -> Result<HttpResponse> {
    let storage = &config.storage_path;
    let older_than_days = body
        .get("older_than_days")
        .and_then(|v| v.as_i64())
        .unwrap_or(90) as i32;

    let dry_run = body
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let compression_method = body
        .get("compression_method")
        .and_then(|v| v.as_str())
        .unwrap_or("gzip");

    let use_crf = compression_method == "crf";

    let crf_value = body
        .get("crf_value")
        .and_then(|v| v.as_i64())
        .unwrap_or(23)
        .clamp(10, 40) as i32;

    let compression_level = body
        .get("compression_level")
        .and_then(|v| v.as_i64())
        .unwrap_or(6)
        .clamp(1, 9) as i32;

    let user_id_filter = body
        .get("user_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());

    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;

    let cutoff_date = Utc::now() - chrono::Duration::days(older_than_days as i64);

    // Get videos from database (use content_path for real file, fall back to file_path)
    let videos = if let Some(uid) = user_id_filter {
        sqlx::query(
            "SELECT id, user_id, COALESCE(content_path, file_path) AS resolved_path, file_size_bytes, thumbnail_path FROM videos WHERE uploaded_at < $1 AND user_id = $2"
        )
        .bind(cutoff_date)
        .bind(uid)
        .fetch_all(pool.get_ref())
        .await
    } else {
        sqlx::query(
            "SELECT id, user_id, COALESCE(content_path, file_path) AS resolved_path, file_size_bytes, thumbnail_path FROM videos WHERE uploaded_at < $1"
        )
        .bind(cutoff_date)
        .fetch_all(pool.get_ref())
        .await
    }
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    // Calculate sizes and check existence
    let mut files_found: i64 = 0;
    let mut total_size_bytes: i64 = 0;
    let mut files_on_disk: i64 = 0;

    struct VideoInfo {
        id: Uuid,
        user_id: Uuid,
        resolved_path: String,
        file_size: i64,
        thumbnail_path: Option<String>,
    }

    let mut video_list: Vec<VideoInfo> = Vec::new();

    for row in &videos {
        let vid_id: Uuid = row.get("id");
        let user_id: Uuid = row.get("user_id");
        let resolved_path: String = row.get("resolved_path");
        let db_size: i64 = row.get("file_size_bytes");
        let thumbnail_path: Option<String> = row.try_get("thumbnail_path").ok();

        files_found += 1;
        total_size_bytes += db_size;

        let abs_path = format!("{}/{}", storage, resolved_path);
        if Path::new(&abs_path).exists() {
            files_on_disk += 1;
            video_list.push(VideoInfo {
                id: vid_id,
                user_id,
                resolved_path,
                file_size: db_size,
                thumbnail_path,
            });
        }
    }

    if dry_run {
        return Ok(HttpResponse::Ok().json(json!({
            "message": "Dry run completed",
            "dry_run": true,
            "cutoff_date": cutoff_date.to_rfc3339(),
            "older_than_days": older_than_days,
            "files_found": files_found,
            "files_on_disk": files_on_disk,
            "files_archived": 0,
            "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
            "archived_size_mb": 0.0,
            "compression_method": if use_crf { "crf" } else { "gzip" },
        })));
    }

    // Actually archive
    let mut files_archived: i64 = 0;
    let mut archived_size_bytes: i64 = 0;
    let archive_dir = PathBuf::from(format!("{}/archived/videos", storage));
    fs::create_dir_all(&archive_dir)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    for video in &video_list {
        let abs_path = format!("{}/{}", storage, video.resolved_path);
        let src = Path::new(&abs_path);
        if !src.exists() {
            continue;
        }

        // Skip videos with active/pending jobs
        let active_jobs: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM jobs WHERE input_video_id = $1 AND status IN ('pending', 'processing', 'queued')"
        )
        .bind(video.id)
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or((0,));

        if active_jobs.0 > 0 {
            tracing::info!("Skipping video {} — {} active job(s)", video.id, active_jobs.0);
            continue;
        }

        let ext = if use_crf { "mp4" } else { "mp4.gz" };
        let archive_filename = format!("{}_{}.{}", video.id, Utc::now().timestamp(), ext);
        let archive_path = archive_dir.join(&archive_filename);

        let actual_archive_size: i64;

        if use_crf {
            match archive_with_crf(src, &archive_path, crf_value).await {
                Ok(sz) => { actual_archive_size = sz; }
                Err(e) => { tracing::warn!("CRF compress failed for {}: {}", video.id, e); continue; }
            }
        } else {
            match archive_with_gzip(src, &archive_path, compression_level).await {
                Ok(sz) => { actual_archive_size = sz; }
                Err(e) => { tracing::warn!("Gzip compress failed for {}: {}", video.id, e); continue; }
            }
        }

        // Insert archive record
        let archive_id = Uuid::new_v4();
        match sqlx::query(
            r#"INSERT INTO archived_files
            (id, file_id, file_type, user_id, original_path, archive_path,
             file_size_bytes, archive_size_bytes, archived_by, archive_reason, compressed, status)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, true, 'active')"#
        )
        .bind(archive_id)
        .bind(video.id)
        .bind("video")
        .bind(Some(video.user_id))
        .bind(&abs_path)
        .bind(archive_path.to_string_lossy().to_string())
        .bind(video.file_size)
        .bind(actual_archive_size)
        .bind(Some(admin_id))
        .bind(format!("Bulk archive: older than {} days", older_than_days))
        .execute(pool.get_ref())
        .await
        {
            Ok(_) => {
                files_archived += 1;
                archived_size_bytes += actual_archive_size;
                // Delete original video after successful archive
                if let Err(e) = fs::remove_file(src) {
                    tracing::warn!("Failed to delete original video {}: {}", video.id, e);
                }
                // Also delete the thumbnail — it lives in the same shard directory
                if let Some(ref thumb_rel) = video.thumbnail_path {
                    let thumb_abs = format!("{}/{}", storage, thumb_rel);
                    if Path::new(&thumb_abs).exists() {
                        if let Err(e) = fs::remove_file(&thumb_abs) {
                            tracing::warn!("Failed to delete thumbnail for video {}: {}", video.id, e);
                        } else {
                            tracing::info!("Deleted thumbnail for archived video {}: {}", video.id, thumb_rel);
                        }
                    }
                }
            }
            Err(e) => {
                tracing::warn!("Failed to insert archive record for video {}: {}", video.id, e);
                let _ = fs::remove_file(&archive_path);
            }
        }

        let _ = log_file_access(pool.get_ref(), video.id, "video", &abs_path, "archive", Some(admin_id), &req).await;
    }

    // Log admin action
    log_admin_action(
        pool.get_ref(),
        admin_id,
        "ARCHIVE_VIDEOS",
        "STORAGE",
        None,
        json!({
            "older_than_days": older_than_days,
            "files_found": files_found,
            "files_on_disk": files_on_disk,
            "files_archived": files_archived,
            "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
            "archived_size_mb": archived_size_bytes as f64 / (1024.0 * 1024.0),
            "compression_method": if use_crf { "crf" } else { "gzip" },
        }),
    ).await;

    Ok(HttpResponse::Ok().json(json!({
        "message": "Video archiving completed",
        "dry_run": false,
        "cutoff_date": cutoff_date.to_rfc3339(),
        "older_than_days": older_than_days,
        "files_found": files_found,
        "files_on_disk": files_on_disk,
        "files_archived": files_archived,
        "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
        "archived_size_mb": archived_size_bytes as f64 / (1024.0 * 1024.0),
        "compression_method": if use_crf { "crf" } else { "gzip" },
    })))
}

// ============================================================================
// Bulk Archive: Job Outputs
// ============================================================================

/// Archive old job output files from cache
/// POST /admin-api/archive/outputs
/// Body: { "older_than_days": 30, "dry_run": true, "status_filter": "completed",
///         "compression_method": "gzip"|"crf", "compression_level": 6, "crf_value": 23 }
pub async fn archive_job_outputs(
    pool: web::Data<PgPool>,
    config: web::Data<crate::config::Config>,
    claims: web::ReqData<Claims>,
    req: HttpRequest,
    body: web::Json<serde_json::Value>,
) -> Result<HttpResponse> {
    let storage = &config.storage_path;
    let older_than_days = body
        .get("older_than_days")
        .and_then(|v| v.as_i64())
        .unwrap_or(30) as i32;

    let dry_run = body
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let compression_method = body
        .get("compression_method")
        .and_then(|v| v.as_str())
        .unwrap_or("gzip");

    let use_crf = compression_method == "crf";

    let crf_value = body
        .get("crf_value")
        .and_then(|v| v.as_i64())
        .unwrap_or(23)
        .clamp(10, 40) as i32;

    let compression_level = body
        .get("compression_level")
        .and_then(|v| v.as_i64())
        .unwrap_or(6)
        .clamp(1, 9) as i32;

    let status_filter = body
        .get("status_filter")
        .and_then(|v| v.as_str());

    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;

    let cutoff_date = Utc::now() - chrono::Duration::days(older_than_days as i64);

    // Get completed jobs with output_path
    let jobs = if let Some(status) = status_filter {
        sqlx::query(
            "SELECT id, user_id, output_path, COALESCE(output_file_size_bytes, 0) AS size_bytes FROM jobs WHERE output_path IS NOT NULL AND completed_at < $1 AND status = $2::job_status"
        )
        .bind(cutoff_date)
        .bind(status)
        .fetch_all(pool.get_ref())
        .await
    } else {
        sqlx::query(
            "SELECT id, user_id, output_path, COALESCE(output_file_size_bytes, 0) AS size_bytes FROM jobs WHERE output_path IS NOT NULL AND completed_at < $1 AND status IN ('completed', 'failed')"
        )
        .bind(cutoff_date)
        .fetch_all(pool.get_ref())
        .await
    }
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    struct JobInfo {
        id: Uuid,
        user_id: Uuid,
        output_path: String,
        size_bytes: i64,
    }

    let mut files_found: i64 = 0;
    let mut total_size_bytes: i64 = 0;
    let mut files_on_disk: i64 = 0;
    let mut job_list: Vec<JobInfo> = Vec::new();

    for row in &jobs {
        let job_id: Uuid = row.get("id");
        let user_id: Uuid = row.get("user_id");
        let output_path: String = row.get("output_path");
        let size_bytes: i64 = row.get("size_bytes");

        files_found += 1;
        total_size_bytes += size_bytes;

        let abs_path = format!("{}/{}", storage, output_path);
        if Path::new(&abs_path).exists() {
            files_on_disk += 1;
            // Use actual disk size if DB has 0
            let actual_size = if size_bytes > 0 {
                size_bytes
            } else {
                fs::metadata(&abs_path).map(|m| m.len() as i64).unwrap_or(0)
            };
            if size_bytes == 0 {
                total_size_bytes += actual_size;
            }
            job_list.push(JobInfo {
                id: job_id,
                user_id,
                output_path,
                size_bytes: actual_size,
            });
        }
    }

    if dry_run {
        return Ok(HttpResponse::Ok().json(json!({
            "message": "Dry run completed",
            "dry_run": true,
            "cutoff_date": cutoff_date.to_rfc3339(),
            "older_than_days": older_than_days,
            "files_found": files_found,
            "files_on_disk": files_on_disk,
            "files_archived": 0,
            "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
            "archived_size_mb": 0.0,
            "compression_method": if use_crf { "crf" } else { "gzip" },
        })));
    }

    let mut files_archived: i64 = 0;
    let mut archived_size_bytes: i64 = 0;
    let archive_dir = PathBuf::from(format!("{}/archived/outputs", storage));
    fs::create_dir_all(&archive_dir)
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    for job in &job_list {
        let abs_path = format!("{}/{}", storage, job.output_path);
        let src = Path::new(&abs_path);
        if !src.exists() {
            continue;
        }

        let ext = if use_crf { "mp4" } else { "mp4.gz" };
        let archive_filename = format!("job_{}_{}.{}", job.id, Utc::now().timestamp(), ext);
        let archive_path = archive_dir.join(&archive_filename);

        let actual_archive_size: i64;

        if use_crf {
            match archive_with_crf(src, &archive_path, crf_value).await {
                Ok(sz) => { actual_archive_size = sz; }
                Err(e) => { tracing::warn!("CRF failed for job {}: {}", job.id, e); continue; }
            }
        } else {
            match archive_with_gzip(src, &archive_path, compression_level).await {
                Ok(sz) => { actual_archive_size = sz; }
                Err(e) => { tracing::warn!("Gzip failed for job {}: {}", job.id, e); continue; }
            }
        }

        let archive_id = Uuid::new_v4();
        match sqlx::query(
            r#"INSERT INTO archived_files
            (id, file_id, file_type, user_id, original_path, archive_path,
             file_size_bytes, archive_size_bytes, archived_by, archive_reason, compressed, status)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, true, 'active')"#
        )
        .bind(archive_id)
        .bind(job.id)
        .bind("output")
        .bind(Some(job.user_id))
        .bind(&abs_path)
        .bind(archive_path.to_string_lossy().to_string())
        .bind(job.size_bytes)
        .bind(actual_archive_size)
        .bind(Some(admin_id))
        .bind(format!("Bulk archive: job output older than {} days", older_than_days))
        .execute(pool.get_ref())
        .await
        {
            Ok(_) => {
                files_archived += 1;
                archived_size_bytes += actual_archive_size;
                if let Err(e) = fs::remove_file(src) {
                    tracing::warn!("Failed to delete original output {}: {}", job.id, e);
                }
            }
            Err(e) => {
                tracing::warn!("Failed to insert archive record for job output {}: {}", job.id, e);
                let _ = fs::remove_file(&archive_path);
            }
        }

        let _ = log_file_access(pool.get_ref(), job.id, "output", &abs_path, "archive", Some(admin_id), &req).await;
    }

    // Log admin action
    log_admin_action(
        pool.get_ref(),
        admin_id,
        "ARCHIVE_OUTPUTS",
        "STORAGE",
        None,
        json!({
            "older_than_days": older_than_days,
            "files_found": files_found,
            "files_on_disk": files_on_disk,
            "files_archived": files_archived,
            "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
            "archived_size_mb": archived_size_bytes as f64 / (1024.0 * 1024.0),
            "compression_method": if use_crf { "crf" } else { "gzip" },
        }),
    ).await;

    Ok(HttpResponse::Ok().json(json!({
        "message": "Job output archiving completed",
        "dry_run": false,
        "cutoff_date": cutoff_date.to_rfc3339(),
        "older_than_days": older_than_days,
        "files_found": files_found,
        "files_on_disk": files_on_disk,
        "files_archived": files_archived,
        "total_size_mb": total_size_bytes as f64 / (1024.0 * 1024.0),
        "archived_size_mb": archived_size_bytes as f64 / (1024.0 * 1024.0),
        "compression_method": if use_crf { "crf" } else { "gzip" },
    })))
}

/// GET /admin-api/archive/schedule - Get auto-archive schedule settings
pub async fn get_archive_schedule(
    _req: HttpRequest,
    pool: web::Data<PgPool>,
    _claims: web::ReqData<Claims>,
) -> Result<HttpResponse> {
    // Get cleanup settings that have cron schedules
    let schedules = sqlx::query(
        r#"
        SELECT 
            id, name, target_type, filters, delete_after_days, 
            archive_before_delete, schedule_cron, schedule_enabled,
            last_run_at, next_run_at, total_runs, files_deleted_total,
            bytes_freed_total, created_at, updated_at
        FROM cleanup_settings
        WHERE schedule_cron IS NOT NULL
        ORDER BY created_at DESC
        "#
    )
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

    let mut result = vec![];
    
    for row in schedules {
        result.push(json!({
            "id": row.get::<Uuid, _>("id"),
            "name": row.get::<String, _>("name"),
            "target_type": row.get::<String, _>("target_type"),
            "filters": row.get::<Option<serde_json::Value>, _>("filters"),
            "delete_after_days": row.get::<Option<i32>, _>("delete_after_days"),
            "archive_before_delete": row.get::<bool, _>("archive_before_delete"),
            "schedule_cron": row.get::<Option<String>, _>("schedule_cron"),
            "schedule_enabled": row.get::<bool, _>("schedule_enabled"),
            "last_run_at": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_run_at"),
            "next_run_at": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("next_run_at"),
            "total_runs": row.get::<i32, _>("total_runs"),
            "files_deleted": row.get::<i32, _>("files_deleted_total"),
            "bytes_freed": row.get::<i64, _>("bytes_freed_total"),
            "created_at": row.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            "updated_at": row.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
        }));
    }

    Ok(HttpResponse::Ok().json(json!({
        "schedules": result,
        "total": result.len(),
        "active_count": result.iter().filter(|s| s["schedule_enabled"].as_bool().unwrap_or(false)).count()
    })))
}

/// PUT /admin-api/archive/schedule - Update or create auto-archive schedule
pub async fn update_archive_schedule(
    _req: HttpRequest,
    pool: web::Data<PgPool>,
    claims: web::ReqData<Claims>,
    body: web::Json<serde_json::Value>,
) -> Result<HttpResponse> {
    let schedule_id = body.get("id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());

    let target_type = body.get("target_type")
        .and_then(|v| v.as_str())
        .ok_or_else(|| actix_web::error::ErrorBadRequest("target_type is required"))?;

    let delete_after_days = body.get("delete_after_days")
        .and_then(|v| v.as_i64())
        .unwrap_or(30) as i32;

    let archive_before_delete = body.get("archive_before_delete")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let schedule_cron = body.get("schedule_cron")
        .and_then(|v| v.as_str())
        .ok_or_else(|| actix_web::error::ErrorBadRequest("schedule_cron is required"))?;

    let schedule_enabled = body.get("schedule_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let name = body.get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| actix_web::error::ErrorBadRequest("name is required"))?;

    let filters = body.get("filters")
        .cloned();

    let _admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|e| actix_web::error::ErrorBadRequest(e))?;

    if let Some(id) = schedule_id {
        // Update existing schedule
        sqlx::query(
            r#"
            UPDATE cleanup_settings
            SET name = $2, target_type = $3, delete_after_days = $4, 
                archive_before_delete = $5, schedule_cron = $6,
                schedule_enabled = $7, filters = $8, updated_at = NOW()
            WHERE id = $1
            "#
        )
        .bind(id)
        .bind(name)
        .bind(target_type)
        .bind(delete_after_days)
        .bind(archive_before_delete)
        .bind(schedule_cron)
        .bind(schedule_enabled)
        .bind(filters)
        .execute(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

        Ok(HttpResponse::Ok().json(json!({
            "success": true,
            "message": "Schedule updated",
            "schedule_id": id
        })))
    } else {
        // Create new schedule
        let new_id = Uuid::new_v4();
        sqlx::query(
            r#"
            INSERT INTO cleanup_settings
            (id, name, target_type, delete_after_days, archive_before_delete, 
             schedule_cron, schedule_enabled, filters, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NOW(), NOW())
            "#
        )
        .bind(new_id)
        .bind(name)
        .bind(target_type)
        .bind(delete_after_days)
        .bind(archive_before_delete)
        .bind(schedule_cron)
        .bind(schedule_enabled)
        .bind(filters)
        .execute(pool.get_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(e))?;

        Ok(HttpResponse::Created().json(json!({
            "success": true,
            "message": "Schedule created",
            "schedule_id": new_id
        })))
    }
}
