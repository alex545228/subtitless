use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Type, Postgres, Decode, Encode};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize, FromRow)]
pub struct Font {
    pub id: Uuid,
    pub name: String,
    pub file_path: String,
    pub font_family: String,
    pub font_style: String,
    pub font_weight: i32,
    pub color: String,
    pub outline_color: Option<String>,
    pub outline_width: Option<f32>,
    pub shadow_offset_x: Option<f32>,
    pub shadow_offset_y: Option<f32>,
    pub shadow_color: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateFontRequest {
    pub name: String,
    pub font_family: String,
    pub font_style: String,
    pub font_weight: i32,
    pub color: String,
    pub outline_color: Option<String>,
    pub outline_width: Option<f32>,
    pub shadow_offset_x: Option<f32>,
    pub shadow_offset_y: Option<f32>,
    pub shadow_color: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub enum JobStatus {
    Pending,
    Uploading,
    Transcribing,
    Processing,
    Completed,
    Failed,
}

impl Type<Postgres> for JobStatus {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        sqlx::postgres::PgTypeInfo::with_name("job_status")
    }
}

impl<'r> Decode<'r, Postgres> for JobStatus {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let s = <&str as Decode<Postgres>>::decode(value)?;
        match s {
            "pending" => Ok(JobStatus::Pending),
            "uploading" => Ok(JobStatus::Uploading),
            "transcribing" => Ok(JobStatus::Transcribing),
            "processing" => Ok(JobStatus::Processing),
            "completed" => Ok(JobStatus::Completed),
            "failed" => Ok(JobStatus::Failed),
            other => Err(format!("Unknown job status: {}", other).into()),
        }
    }
}

impl<'q> Encode<'q, Postgres> for JobStatus {
    fn encode_by_ref(&self, buf: &mut sqlx::postgres::PgArgumentBuffer) -> sqlx::encode::IsNull {
        let s = match self {
            JobStatus::Pending => "pending",
            JobStatus::Uploading => "uploading",
            JobStatus::Transcribing => "transcribing", 
            JobStatus::Processing => "processing",
            JobStatus::Completed => "completed",
            JobStatus::Failed => "failed",
        };
        <&str as Encode<Postgres>>::encode(s, buf)
    }
}

#[derive(Debug, Serialize, Deserialize, FromRow)]
pub struct Job {
    pub id: Uuid,
    pub video_path: String,
    pub output_path: Option<String>,
    pub status: JobStatus,
    pub progress: f32,
    pub error_message: Option<String>,
    pub font_id: Option<Uuid>,
    pub transcription_json: Option<serde_json::Value>,
    pub subtitle_settings: Option<serde_json::Value>,
    pub processing_time_ms: Option<i64>,
    pub file_size_bytes: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProcessVideoRequest {
    pub video_id: Uuid,
    pub font_id: Uuid,
    pub transcription_json: Option<serde_json::Value>,
    pub subtitle_settings: SubtitleSettings,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SubtitleSettings {
    pub font_size: f32,
    pub position_y: f32, // Position from bottom as percentage (0.0-1.0)
    pub max_words_per_line: usize,
    pub max_lines: usize,
    pub background_opacity: f32,
    pub animation_style: AnimationStyle,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnimationStyle {
    None,
    FadeIn,
    SlideUp,
    TypeWriter,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TranscriptionSegment {
    pub start: f32,
    pub end: f32,
    pub text: String,
    pub confidence: Option<f32>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WhisperTranscription {
    pub segments: Vec<TranscriptionSegment>,
    pub language: String,
}

impl Default for SubtitleSettings {
    fn default() -> Self {
        Self {
            font_size: 24.0,
            position_y: 0.2,
            max_words_per_line: 8,
            max_lines: 2,
            background_opacity: 0.7,
            animation_style: AnimationStyle::FadeIn,
        }
    }
}