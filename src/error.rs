use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use thiserror::Error;
use std::error::Error as StdError;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),
    
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    
    #[error("Multipart error: {0}")]
    Multipart(#[from] axum::extract::multipart::MultipartError),
    
    #[error("RabbitMQ error: {0}")]
    Lapin(#[from] lapin::Error),
    
    #[error("Bad request: {0}")]
    BadRequest(String),
    
    #[error("UTF-8 error: {0}")]
    Utf8(#[from] std::str::Utf8Error),
    
    #[error("Video processing error: {0}")]
    VideoProcessing(String),
    
    #[error("Transcription error: {0}")]
    Transcription(String),
    
    #[error("Font error: {0}")]
    Font(String),
    
    #[error("Validation error: {0}")]
    Validation(String),
    
    #[error("Not found: {0}")]
    NotFound(String),
    
    #[error("Internal server error: {0}")]
    Internal(String),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, error_message) = match &self {
            AppError::Database(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Database error"),
            AppError::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "File system error"),
            AppError::Json(_) => (StatusCode::BAD_REQUEST, "Invalid JSON"),
            AppError::Multipart(_) => (StatusCode::BAD_REQUEST, "Multipart form error"),
            AppError::Lapin(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Message queue error"),
            AppError::BadRequest(_) => (StatusCode::BAD_REQUEST, "Bad request"),
            AppError::Utf8(_) => (StatusCode::BAD_REQUEST, "UTF-8 encoding error"),
            AppError::VideoProcessing(_) => (StatusCode::UNPROCESSABLE_ENTITY, "Video processing failed"),
            AppError::Transcription(_) => (StatusCode::UNPROCESSABLE_ENTITY, "Transcription failed"),
            AppError::Font(_) => (StatusCode::UNPROCESSABLE_ENTITY, "Font error"),
            AppError::Validation(_) => (StatusCode::BAD_REQUEST, "Validation error"),
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, "Resource not found"),
            AppError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Internal server error"),
        };

        let body = Json(json!({
            "error": error_message,
            "message": self.to_string()
        }));

        (status, body).into_response()
    }
}