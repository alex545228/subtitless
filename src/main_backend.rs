use axum::{
    extract::{Extension, Multipart, Path, Query},
    http::StatusCode,
    response::Json,
    routing::{get, post},
    Router, Server,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::fs;
use tower::ServiceBuilder;
use tower_http::cors::CorsLayer;
use tracing::{error, info, warn};
use uuid::Uuid;

mod config;
mod database;
mod error;
mod models;

use config::Config;
use error::AppError;

pub type AppState = Arc<AppStateInner>;

pub struct AppStateInner {
    pub config: Config,
    pub db: sqlx::PgPool,
    pub amqp: Arc<lapin::Connection>,
}

#[derive(Serialize, Deserialize)]
struct UploadResponse {
    job_id: Uuid,
    message: String,
}

#[derive(Serialize, Deserialize)]
struct TranscribeRequest {
    video_id: Uuid,
    language: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SubtitleRequest {
    video_id: Uuid,
    subtitle_file: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct ProcessRequest {
    video_id: Uuid,
    font_id: Option<Uuid>,
}

#[derive(Serialize, Deserialize)]
struct JobResponse {
    id: Uuid,
    video_path: Option<String>,
    status: String,
    progress: f64,
    transcript_path: Option<String>,
    subtitle_path: Option<String>,
    output_path: Option<String>,
    error_message: Option<String>,
    created_at: String,
    updated_at: String,
}

// API Handlers

async fn upload_video(
    state: Extension<AppState>,
    mut multipart: Multipart,
) -> Result<Json<UploadResponse>, AppError> {
    info!("Starting video upload");

    let mut video_data: Option<Vec<u8>> = None;
    let mut filename: Option<String> = None;

    while let Some(field) = multipart.next_field().await? {
        let field_name = field.name().unwrap_or("");
        
        if field_name == "video" {
            filename = field.file_name().map(String::from);
            video_data = Some(field.bytes().await?.to_vec());
            info!("Received video file: {:?}, size: {} bytes", filename, video_data.as_ref().unwrap().len());
            break;
        }
    }

    let video_data = video_data.ok_or_else(|| AppError::BadRequest("No video file provided".into()))?;
    let filename = filename.unwrap_or_else(|| format!("video_{}.mp4", Uuid::new_v4()));

    // Create job record
    let job_id = Uuid::new_v4();
    let video_path = format!("{}/{}", state.config.uploads_dir, filename);

    // Save video file
    fs::create_dir_all(&state.config.uploads_dir).await?;
    fs::write(&video_path, &video_data).await?;
    info!("Video saved to: {}", video_path);

    // Insert job into database
    let job = sqlx::query_as::<_, models::Job>(
        r#"
        INSERT INTO jobs (id, video_path, status, progress, created_at, updated_at)
        VALUES ($1, $2, $3, $4, NOW(), NOW())
        RETURNING *
        "#
    )
    .bind(job_id)
    .bind(video_path.clone())
    .bind(models::JobStatus::Uploading)
    .bind(0.0_f32)
    .fetch_one(&state.db)
    .await?;

    info!("Job created: {:?}", job.id);

    Ok(Json(UploadResponse {
        job_id,
        message: "Video uploaded successfully".to_string(),
    }))
}

async fn transcribe_video(
    state: Extension<AppState>,
    Json(request): Json<TranscribeRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    info!("Starting transcription for job: {}", request.video_id);

    // Update job status
    sqlx::query("UPDATE jobs SET status = $1, updated_at = NOW() WHERE id = $2")
        .bind(models::JobStatus::Transcribing)
        .bind(request.video_id)
        .execute(&state.db)
    .await?;

    // Send transcription task to queue
    let channel = state.amqp.create_channel().await?;
    
    let task = serde_json::json!({
        "job_id": request.video_id,
        "language": request.language.unwrap_or_else(|| "auto".to_string())
    });

    channel
        .basic_publish(
            "",
            "transcription_queue",
            lapin::options::BasicPublishOptions::default(),
            task.to_string().as_bytes(),
            lapin::BasicProperties::default(),
        )
        .await?;

    info!("Transcription task queued for job: {}", request.video_id);

    Ok(Json(serde_json::json!({
        "message": "Transcription started",
        "job_id": request.video_id
    })))
}

async fn upload_subtitle(
    state: Extension<AppState>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, AppError> {
    info!("Starting subtitle upload");

    let mut subtitle_data: Option<Vec<u8>> = None;
    let mut job_id: Option<Uuid> = None;

    while let Some(field) = multipart.next_field().await? {
        let field_name = field.name().unwrap_or("");
        
        match field_name {
            "subtitle_file" => {
                subtitle_data = Some(field.bytes().await?.to_vec());
            },
            "video_id" => {
                if let Ok(id) = field.text().await?.parse::<Uuid>() {
                    job_id = Some(id);
                }
            },
            _ => {}
        }
    }

    let subtitle_data = subtitle_data.ok_or_else(|| AppError::BadRequest("No subtitle data provided".into()))?;
    let subtitle_data = std::str::from_utf8(&subtitle_data)?;
    
    // Обновляем job с данными субтитров
    let job_id = job_id.ok_or_else(|| AppError::BadRequest("No video_id provided".into()))?;

    // Update job record
    sqlx::query("UPDATE jobs SET subtitle_settings = $1, status = $2, updated_at = NOW() WHERE id = $3")
        .bind(serde_json::to_value(&subtitle_data)?)
        .bind(models::JobStatus::Processing)
        .bind(job_id)
        .execute(&state.db)
    .await?;

    info!("Subtitle file uploaded for job: {}", job_id);

    Ok(Json(serde_json::json!({
        "message": "Subtitle uploaded successfully",
        "job_id": job_id
    })))
}

async fn process_video(
    state: Extension<AppState>,
    Json(request): Json<ProcessRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    info!("Starting video processing for job: {}", request.video_id);

    // Update job status
    sqlx::query("UPDATE jobs SET status = $1, updated_at = NOW() WHERE id = $2")
        .bind(models::JobStatus::Processing)
        .bind(request.video_id)
        .execute(&state.db)
    .await?;

    // Send processing task to queue
    let channel = state.amqp.create_channel().await?;
    
    let task = serde_json::json!({
        "job_id": request.video_id,
        "font_id": request.font_id
    });

    channel
        .basic_publish(
            "",
            "video_processing_queue",
            lapin::options::BasicPublishOptions::default(),
            task.to_string().as_bytes(),
            lapin::BasicProperties::default(),
        )
        .await?;

    info!("Processing task queued for job: {}", request.video_id);

    Ok(Json(serde_json::json!({
        "message": "Processing started",
        "job_id": request.video_id
    })))
}

async fn get_job_status(
    state: Extension<AppState>,
    Path(job_id): Path<Uuid>,
) -> Result<Json<JobResponse>, AppError> {
    let job = sqlx::query_as::<_, models::Job>("SELECT * FROM jobs WHERE id = $1")
        .bind(job_id)
        .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Job not found".into()))?;

    Ok(Json(JobResponse {
        id: job.id,
        video_path: Some(job.video_path),
        status: format!("{:?}", job.status),
        progress: job.progress as f64,
        transcript_path: None, // Теперь в transcription_json
        subtitle_path: None,   // Теперь в subtitle_settings  
        output_path: job.output_path,
        error_message: job.error_message,
        created_at: job.created_at.to_rfc3339(),
        updated_at: job.updated_at.to_rfc3339(),
    }))
}

async fn list_fonts(
    state: Extension<AppState>,
) -> Result<Json<Vec<models::Font>>, AppError> {
    let fonts = sqlx::query_as::<_, models::Font>("SELECT * FROM fonts ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await?;

    Ok(Json(fonts))
}

async fn upload_font(
    state: Extension<AppState>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, AppError> {
    info!("Starting font upload");

    let mut font_data: Option<Vec<u8>> = None;
    let mut font_name: Option<String> = None;
    let mut filename: Option<String> = None;

    while let Some(field) = multipart.next_field().await? {
        let field_name = field.name().unwrap_or("");
        
        match field_name {
            "font_file" => {
                filename = field.file_name().map(String::from);
                font_data = Some(field.bytes().await?.to_vec());
            },
            "name" => {
                font_name = Some(field.text().await?);
            },
            _ => {}
        }
    }

    let font_data = font_data.ok_or_else(|| AppError::BadRequest("No font file provided".into()))?;
    let font_name = font_name.ok_or_else(|| AppError::BadRequest("No font name provided".into()))?;
    let filename = filename.unwrap_or_else(|| format!("{}.ttf", Uuid::new_v4()));

    // Create fonts directory
    let fonts_dir = format!("{}/fonts", state.config.uploads_dir);
    fs::create_dir_all(&fonts_dir).await?;

    // Save font file
    let font_path = format!("{}/{}", fonts_dir, filename);
    fs::write(&font_path, &font_data).await?;

    // Insert font into database
    let font_id = Uuid::new_v4();
    let font = sqlx::query_as::<_, models::Font>(
        r#"
        INSERT INTO fonts (id, name, file_path, font_family, font_style, font_weight, color, created_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7, NOW())
        RETURNING *
        "#
    )
    .bind(font_id)
    .bind(font_name)
    .bind(font_path)
    .bind("custom".to_string())
    .bind("normal".to_string())
    .bind(400_i32)
    .bind("#FFFFFF".to_string())
    .fetch_one(&state.db)
    .await?;

    info!("Font uploaded: {:?}", font.name);

    Ok(Json(serde_json::json!({
        "message": "Font uploaded successfully",
        "font_id": font.id,
        "font_name": font.name
    })))
}

async fn delete_font(
    state: Extension<AppState>,
    Path(font_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Get font info first
    let font = sqlx::query_as::<_, models::Font>("SELECT * FROM fonts WHERE id = $1")
        .bind(font_id)
        .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Font not found".into()))?;

    // Delete font file if exists
    if let Err(e) = fs::remove_file(&font.file_path).await {
        warn!("Could not delete font file {}: {}", font.file_path, e);
    }

    // Delete font from database
    sqlx::query("DELETE FROM fonts WHERE id = $1")
        .bind(font_id)
        .execute(&state.db)
    .await?;

    info!("Font deleted: {:?}", font.name);

    Ok(Json(serde_json::json!({
        "message": "Font deleted successfully"
    })))
}

async fn list_jobs(
    state: Extension<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Vec<JobResponse>>, AppError> {
    let limit = params.get("limit")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(50);
    
    let offset = params.get("offset")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);

    let jobs = sqlx::query_as::<_, models::Job>("SELECT * FROM jobs ORDER BY created_at DESC LIMIT $1 OFFSET $2")
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
    .await?;

    let job_responses: Vec<JobResponse> = jobs.into_iter().map(|job| {
        JobResponse {
            id: job.id,
            video_path: Some(job.video_path),
            status: format!("{:?}", job.status),
            progress: job.progress as f64,
            transcript_path: None, // Теперь в transcription_json
            subtitle_path: None,   // Теперь в subtitle_settings
            output_path: job.output_path,
            error_message: job.error_message,
            created_at: job.created_at.to_rfc3339(),
            updated_at: job.updated_at.to_rfc3339(),
        }
    }).collect();

    Ok(Json(job_responses))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    info!("Starting Subtitless API Backend...");

    // Load configuration
    let config = Config::from_env()?;
    info!("Backend config: host={}, port={}", config.host, config.port);
    
    // Connect to database
    info!("Connecting to database: {}", config.database_url);
    let db = database::connect(&config.database_url).await?;
    info!("Database connected successfully");

    // Connect to RabbitMQ
    info!("Connecting to RabbitMQ: {}", config.rabbitmq_url);
    let amqp: Arc<lapin::Connection> = Arc::new(
        lapin::Connection::connect(&config.rabbitmq_url, lapin::ConnectionProperties::default()).await?
    );
    info!("RabbitMQ connected successfully");

    // Initialize queues
    let channel = amqp.create_channel().await?;
    
    // Declare durable queues
    for queue_name in &["transcription_queue", "video_processing_queue"] {
        channel
            .queue_declare(
                queue_name,
                lapin::options::QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                lapin::types::FieldTable::default(),
            )
            .await?;
        info!("Queue '{}' declared", queue_name);
    }

    let app_state = Arc::new(AppStateInner {
        config: config.clone(),
        db,
        amqp,
    });

    // Build API routes
    let app = Router::new()
        // Upload and processing endpoints
        .route("/api/upload", post(upload_video))
        .route("/api/transcribe", post(transcribe_video))
        .route("/api/subtitle", post(upload_subtitle))
        .route("/api/process", post(process_video))
        
        // Job management
        .route("/api/jobs/:id", get(get_job_status))
        .route("/api/jobs", get(list_jobs))
        
        // Font management
        .route("/api/fonts", get(list_fonts))
        .route("/api/admin/fonts/upload", post(upload_font))
        .route("/api/admin/fonts/:id/delete", post(delete_font))
        
        .layer(
            ServiceBuilder::new()
                .layer(Extension(app_state))
                .layer(CorsLayer::permissive())
        );

    let addr = format!("{}:{}", config.host, config.port).parse()?;
    
    info!("API Backend server starting on http://{}", addr);
    
    Server::bind(&addr).serve(app.into_make_service()).await?;

    info!("API Backend server stopped");
    Ok(())
}