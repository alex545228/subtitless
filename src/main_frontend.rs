use axum::{
    extract::Extension,
    response::Html,
    routing::get,
    Router, Server,
};
use std::sync::Arc;
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, services::ServeDir};
use tracing::{info, warn};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod config;
mod database;
mod error;
mod models;

use config::Config;
use error::AppError;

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

pub type AppState = Arc<AppStateInner>;

pub struct AppStateInner {
    pub config: Config,
    pub db: sqlx::PgPool,
}

// Простые обработчики для фронтенда
async fn index(_state: Extension<AppState>) -> Result<Html<String>, AppError> {
    let html = include_str!("../templates/index.html");
    Ok(Html(html.to_string()))
}

async fn upload_page(state: Extension<AppState>) -> Result<Html<String>, AppError> {
    // Получаем список шрифтов для отображения в форме
    let fonts = sqlx::query_as::<_, models::Font>("SELECT * FROM fonts ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

    // Генерируем простую HTML страницу с формой
    let fonts_options = fonts.iter()
        .map(|font| format!("<option value=\"{}\">{}</option>", font.id, font.name))
        .collect::<Vec<_>>()
        .join("");

    let html = format!(r#"
    <!DOCTYPE html>
    <html>
    <head>
        <title>Upload Video - Subtitless</title>
        <style>
            body {{ font-family: Arial, sans-serif; margin: 40px; }}
            .container {{ max-width: 800px; margin: 0 auto; }}
            .form-group {{ margin-bottom: 20px; }}
            label {{ display: block; margin-bottom: 5px; font-weight: bold; }}
            input, select, textarea {{ width: 100%; padding: 8px; border: 1px solid #ddd; border-radius: 4px; }}
            button {{ background: #007bff; color: white; padding: 10px 20px; border: none; border-radius: 4px; cursor: pointer; }}
            button:hover {{ background: #0056b3; }}
            .upload-progress {{ display: none; margin-top: 20px; }}
        </style>
    </head>
    <body>
        <div class="container">
            <h1>Upload Video for Subtitles</h1>
            <form id="uploadForm" enctype="multipart/form-data">
                <div class="form-group">
                    <label for="video">Video File:</label>
                    <input type="file" id="video" name="video" accept="video/*" required>
                </div>
                <div class="form-group">
                    <label for="font">Font:</label>
                    <select id="font" name="font_id">
                        <option value="">Select Font</option>
                        {}
                    </select>
                </div>
                <div class="form-group">
                    <label for="language">Language:</label>
                    <select id="language" name="language">
                        <option value="auto">Auto Detect</option>
                        <option value="en">English</option>
                        <option value="ru">Russian</option>
                        <option value="es">Spanish</option>
                        <option value="fr">French</option>
                        <option value="de">German</option>
                    </select>
                </div>
                <button type="submit">Upload and Process</button>
            </form>
            <div id="uploadProgress" class="upload-progress">
                <p>Processing...</p>
                <div id="status"></div>
            </div>
        </div>
        <script>
            document.getElementById('uploadForm').onsubmit = async function(e) {{
                e.preventDefault();
                const formData = new FormData(this);
                const progressDiv = document.getElementById('uploadProgress');
                const statusDiv = document.getElementById('status');
                
                progressDiv.style.display = 'block';
                statusDiv.innerHTML = 'Uploading video...';
                
                try {{
                    // Сначала загружаем видео
                    const uploadResponse = await fetch('http://localhost:3100/api/upload', {{
                        method: 'POST',
                        body: formData
                    }});
                    
                    if (!uploadResponse.ok) {{
                        throw new Error('Upload failed');
                    }}
                    
                    const uploadResult = await uploadResponse.json();
                    statusDiv.innerHTML = 'Video uploaded. Starting transcription...';
                    
                    // Запускаем транскрипцию
                    const transcribeResponse = await fetch('http://localhost:3100/api/transcribe', {{
                        method: 'POST',
                        headers: {{ 'Content-Type': 'application/json' }},
                        body: JSON.stringify({{
                            video_id: uploadResult.job_id,
                            language: formData.get('language') || 'auto'
                        }})
                    }});
                    
                    if (!transcribeResponse.ok) {{
                        throw new Error('Transcription failed');
                    }}
                    
                    statusDiv.innerHTML = 'Transcription started. Check status...';
                    
                }} catch (error) {{
                    statusDiv.innerHTML = 'Error: ' + error.message;
                }}
            }};
        </script>
    </body>
    </html>
    "#, fonts_options);

    Ok(Html(html))
}

async fn admin_dashboard(state: Extension<AppState>) -> Result<Html<String>, AppError> {
    let recent_jobs = sqlx::query_as::<_, models::Job>("SELECT * FROM jobs ORDER BY created_at DESC LIMIT 10")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

    let fonts_count = sqlx::query!("SELECT COUNT(*) as count FROM fonts")
        .fetch_one(&state.db)
        .await
        .map(|row| row.count.unwrap_or(0))
        .unwrap_or(0);

    let html = format!(r#"
    <!DOCTYPE html>
    <html>
    <head>
        <title>Admin Dashboard - Subtitless</title>
        <style>
            body {{ font-family: Arial, sans-serif; margin: 40px; }}
            .container {{ max-width: 1200px; margin: 0 auto; }}
            .stats {{ display: flex; gap: 20px; margin-bottom: 30px; }}
            .stat-card {{ background: #f8f9fa; padding: 20px; border-radius: 8px; flex: 1; }}
            .jobs-table {{ width: 100%; border-collapse: collapse; }}
            .jobs-table th, .jobs-table td {{ padding: 10px; border: 1px solid #ddd; text-align: left; }}
            .jobs-table th {{ background: #f8f9fa; }}
            .nav {{ margin-bottom: 30px; }}
            .nav a {{ margin-right: 20px; text-decoration: none; color: #007bff; }}
        </style>
    </head>
    <body>
        <div class="container">
            <h1>Admin Dashboard</h1>
            <div class="nav">
                <a href="/admin">Dashboard</a>
                <a href="/admin/fonts">Manage Fonts</a>
                <a href="/">Home</a>
            </div>
            
            <div class="stats">
                <div class="stat-card">
                    <h3>Total Jobs</h3>
                    <p>{}</p>
                </div>
                <div class="stat-card">
                    <h3>Available Fonts</h3>
                    <p>{}</p>
                </div>
            </div>

            <h2>Recent Jobs</h2>
            <table class="jobs-table">
                <thead>
                    <tr>
                        <th>ID</th>
                        <th>Video Path</th>
                        <th>Status</th>
                        <th>Progress</th>
                        <th>Created</th>
                    </tr>
                </thead>
                <tbody>
    "#, recent_jobs.len(), fonts_count);

    let mut table_rows = String::new();
    for job in &recent_jobs {
        table_rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{:?}</td><td>{:.1}%</td><td>{}</td></tr>",
            job.id,
            job.video_path,
            job.status,
            job.progress,
            job.created_at.format("%Y-%m-%d %H:%M")
        ));
    }

    let html_end = r#"
                </tbody>
            </table>
        </div>
    </body>
    </html>
    "#;

    Ok(Html(format!("{}{}{}", html, table_rows, html_end)))
}

async fn admin_fonts(state: Extension<AppState>) -> Result<Html<String>, AppError> {
    let fonts = sqlx::query_as::<_, models::Font>("SELECT * FROM fonts ORDER BY created_at DESC")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

    let html = format!(r#"
    <!DOCTYPE html>
    <html>
    <head>
        <title>Manage Fonts - Subtitless Admin</title>
        <style>
            body {{ font-family: Arial, sans-serif; margin: 40px; }}
            .container {{ max-width: 1200px; margin: 0 auto; }}
            .nav {{ margin-bottom: 30px; }}
            .nav a {{ margin-right: 20px; text-decoration: none; color: #007bff; }}
            .upload-btn {{ background: #28a745; color: white; padding: 10px 20px; text-decoration: none; border-radius: 4px; display: inline-block; margin-bottom: 20px; }}
            .fonts-table {{ width: 100%; border-collapse: collapse; }}
            .fonts-table th, .fonts-table td {{ padding: 10px; border: 1px solid #ddd; text-align: left; }}
            .fonts-table th {{ background: #f8f9fa; }}
            .delete-btn {{ background: #dc3545; color: white; padding: 5px 10px; text-decoration: none; border-radius: 4px; font-size: 12px; }}
        </style>
    </head>
    <body>
        <div class="container">
            <h1>Manage Fonts</h1>
            <div class="nav">
                <a href="/admin">Dashboard</a>
                <a href="/admin/fonts">Manage Fonts</a>
                <a href="/">Home</a>
            </div>
            
            <a href="/admin/fonts/upload" class="upload-btn">Upload New Font</a>

            <h2>Available Fonts ({} total)</h2>
            <table class="fonts-table">
                <thead>
                    <tr>
                        <th>Name</th>
                        <th>Family</th>
                        <th>Style</th>
                        <th>Weight</th>
                        <th>Created</th>
                        <th>Actions</th>
                    </tr>
                </thead>
                <tbody>
    "#, fonts.len());

    let mut table_rows = String::new();
    for font in &fonts {
        table_rows.push_str(&format!(
                r##"<tr>
                <td>{}</td>
                <td>{}</td>
                <td>{}</td>
                <td>{}</td>
                <td>{}</td>
                <td><a href="#" class="delete-btn" onclick="deleteFont('{}')">Delete</a></td>
            </tr>"##,
            font.name,
            &font.font_family,
            &font.font_style,
            font.font_weight,
            font.created_at.format("%Y-%m-%d %H:%M "),
            font.id
        ));
    }

    let html_end = r#"
                </tbody>
            </table>
        </div>
        <script>
            function deleteFont(fontId) {
                if (confirm("Are you sure you want to delete this font?")) {
                    fetch("http://localhost:3100/api/admin/fonts/" + fontId + "/delete", {
                        method: "POST"
                    }).then(() => {
                        window.location.reload();
                    }).catch(error => {
                        alert("Error deleting font: " + error.message);
                    });
                }
            }
        </script>
    </body>
    </html>
    "#;

    Ok(Html(format!("{}{}{}", html, table_rows, html_end)))
}

async fn upload_font_form(_state: Extension<AppState>) -> Result<Html<String>, AppError> {
    let html = r#"
    <!DOCTYPE html>
    <html>
    <head>
        <title>Upload Font - Subtitless Admin</title>
        <style>
            body { font-family: Arial, sans-serif; margin: 40px; }
            .container { max-width: 600px; margin: 0 auto; }
            .nav { margin-bottom: 30px; }
            .nav a { margin-right: 20px; text-decoration: none; color: #007bff; }
            .form-group { margin-bottom: 20px; }
            label { display: block; margin-bottom: 5px; font-weight: bold; }
            input, select { width: 100%; padding: 8px; border: 1px solid #ddd; border-radius: 4px; }
            button { background: #007bff; color: white; padding: 10px 20px; border: none; border-radius: 4px; cursor: pointer; }
            button:hover { background: #0056b3; }
        </style>
    </head>
    <body>
        <div class="container">
            <h1>Upload Font</h1>
            <div class="nav">
                <a href="/admin">Dashboard</a>
                <a href="/admin/fonts">Manage Fonts</a>
                <a href="/">Home</a>
            </div>
            
            <form id="fontUploadForm" enctype="multipart/form-data">
                <div class="form-group">
                    <label for="name">Font Name:</label>
                    <input type="text" id="name" name="name" required>
                </div>
                <div class="form-group">
                    <label for="font_file">Font File (.ttf, .otf):</label>
                    <input type="file" id="font_file" name="font_file" accept=".ttf,.otf" required>
                </div>
                <button type="submit">Upload Font</button>
            </form>
        </div>
        <script>
            document.getElementById('fontUploadForm').onsubmit = async function(e) {
                e.preventDefault();
                const formData = new FormData(this);
                
                try {
                    const response = await fetch('http://localhost:3100/api/admin/fonts/upload', {
                        method: 'POST',
                        body: formData
                    });
                    
                    if (response.ok) {
                        alert('Font uploaded successfully!');
                        window.location.href = '/admin/fonts';
                    } else {
                        const error = await response.text();
                        alert('Error uploading font: ' + error);
                    }
                } catch (error) {
                    alert('Error uploading font: ' + error.message);
                }
            };
        </script>
    </body>
    </html>
    "#;
    Ok(Html(html.to_string()))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    info!("Starting Subtitless Frontend...");

    // Load configuration
    let config = Config::from_env()?;
    info!("Frontend config: host={}, port={}", config.host, config.port);
    
    // Connect to database (только для чтения)
    info!("Connecting to database: {}", config.database_url);
    let db = database::connect(&config.database_url).await?;
    info!("Database connected successfully");

    let app_state = Arc::new(AppStateInner {
        config: config.clone(),
        db,
    });

    // Build frontend routes
    let app = Router::new()
        // Public pages
        .route("/", get(index))
        .route("/upload", get(upload_page))
        
        // Admin pages
        .route("/admin", get(admin_dashboard))
        .route("/admin/fonts", get(admin_fonts))
        .route("/admin/fonts/upload", get(upload_font_form))
        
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
    
    info!("Frontend server starting on http://{}", addr);
    
    Server::bind(&addr).serve(app.into_make_service()).await?;

    info!("Frontend server stopped");
    Ok(())
}