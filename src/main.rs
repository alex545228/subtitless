use axum::{
    extract::{multipart::Multipart, Path, Query, Extension},
    http::StatusCode,
    response::{Html, Json},
    routing::{get, post},
    Router, Server,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::fs;
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, services::ServeDir};
use tracing::{info, error};
use lapin::{Connection, ConnectionProperties, options::*};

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
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    info!("Starting subtitless server...");

    // Load configuration
    info!("Loading configuration...");
    let config = Config::from_env()?;
    info!("Configuration loaded: host={}, port={}", config.host, config.port);
    
    // Connect to database
    info!("Connecting to database: {}", config.database_url);
    let db = database::connect(&config.database_url).await?;
    info!("Database connected successfully");
    
    // Run migrations
    info!("Running database migrations...");
    database::migrate(&db).await?;
    info!("Database migrations completed");

    // Connect to RabbitMQ
    info!("Connecting to RabbitMQ: {}", config.rabbitmq_url);
    let conn = Connection::connect(&config.rabbitmq_url, ConnectionProperties::default()).await?;
    let channel = conn.create_channel().await?;
    info!("RabbitMQ connected successfully");

    // Declare queues
    info!("Declaring RabbitMQ queues...");
    channel.queue_declare(
        "whisper_tasks",
        QueueDeclareOptions {
            durable: true,
            ..Default::default()
        },
        Default::default()
    ).await?;
    
    channel.queue_declare(
        "whisper_results", 
        QueueDeclareOptions {
            durable: true,
            ..Default::default()
        },
        Default::default()
    ).await?;
    
    channel.queue_declare(
        "video_overlay_queue",
        QueueDeclareOptions {
            durable: true,
            ..Default::default()
        },
        Default::default()
    ).await?;
    
    channel.queue_declare(
        "video_overlay_results",
        QueueDeclareOptions {
            durable: true,
            ..Default::default()
        },
        Default::default()
    ).await?;

    info!("Connected to RabbitMQ at {}", config.rabbitmq_url);

    let app_state = Arc::new(AppStateInner {
        config: config.clone(),
        db,
    });

    // Build our application with routes
    info!("Building application routes...");
    let app = Router::new()
        // API routes
        .route("/api/upload", post(handlers::upload_video))
        .route("/api/transcribe", post(handlers::transcribe_video))
        .route("/api/subtitle", post(handlers::add_subtitles))
        .route("/api/process", post(handlers::process_video))
        .route("/api/fonts", get(handlers::get_fonts))
        .route("/api/jobs/:id", get(handlers::get_job_status))
        
        // Admin routes
        .route("/admin", get(handlers::admin_dashboard))
        .route("/admin/fonts", get(handlers::admin_fonts))
        .route("/admin/fonts/upload", post(handlers::upload_font))
        .route("/admin/fonts/:id/delete", post(handlers::delete_font))
        
        // Public routes
        .route("/", get(handlers::index))
        .route("/upload", get(handlers::upload_page))
        
        // Static files
        .nest_service("/static", ServeDir::new("static"))
        .nest_service("/uploads", ServeDir::new(&config.uploads_dir))
        .nest_service("/output", ServeDir::new(&config.output_dir))
        
        .layer(
            ServiceBuilder::new()
                .layer(Extension(app_state))
                .layer(CorsLayer::permissive())
        );

    let addr = format!("{}:{}", config.host, config.port).parse()?;
    
    info!("Server starting on http://{}", addr);
    
    // This will block until the server is shut down
    axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .await?;

    info!("Server stopped");
    Ok(())
}