use axum::{
    response::Html,
    routing::get,
    Router,
};
use tokio::net::TcpListener;
use tracing::info;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tracing
    tracing_subscriber::fmt::init();

    info!("Starting simple test server...");

    // Simple test route
    let app = Router::new()
        .route("/", get(|| async { Html("<h1>Subtitless Test Server Running!</h1><p>Server is working correctly.</p>") }))
        .route("/health", get(|| async { "OK" }));

    let listener = TcpListener::bind("0.0.0.0:3000").await?;
    
    info!("Simple test server running on http://0.0.0.0:3000");
    
    axum::serve(listener, app).await?;

    info!("Server stopped");
    Ok(())
}