#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use uuid::Uuid;

// ============================================================================
// Database Enums
// ============================================================================

// Subscription tier helpers
pub fn queue_name_for_priority(priority: i32) -> String {
    let tier_name = match priority {
        1 => "premium",
        2..=4 => "business",
        5..=7 => "economy",
        _ => "free",
    };
    format!("video_processing_{}", tier_name)
}

pub fn priority_from_tier_name(tier_name: &str) -> i32 {
    match tier_name.to_lowercase().as_str() {
        "premium" => 1,
        "business" => 4,
        "economy" => 7,
        "free" => 10,
        _ => 10,
    }
}

pub fn max_resolution_for_tier(tier_name: &str) -> &str {
    match tier_name.to_lowercase().as_str() {
        "premium" => "4K",
        "business" => "1080p",
        "economy" => "720p",
        _ => "480p",
    }
}

pub fn max_fps_for_tier(tier_name: &str) -> i32 {
    match tier_name.to_lowercase().as_str() {
        "premium" => 60,
        _ => 30,
    }
}

pub fn videos_per_month_for_tier(tier_name: &str) -> Option<i32> {
    match tier_name.to_lowercase().as_str() {
        "premium" => None, // unlimited
        "business" => Some(50),
        "economy" => Some(10),
        _ => Some(2),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Pending,
    Processing,
    Completed,
    Failed,
}

impl JobStatus {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Pending => "pending",
            Self::Processing => "processing",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "pending" => Some(Self::Pending),
            "processing" => Some(Self::Processing),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum VideoSource {
    Upload,
    Youtube,
    Tiktok,
    Instagram,
}

impl VideoSource {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Upload => "upload",
            Self::Youtube => "youtube",
            Self::Tiktok => "tiktok",
            Self::Instagram => "instagram",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "upload" => Some(Self::Upload),
            "youtube" => Some(Self::Youtube),
            "tiktok" => Some(Self::Tiktok),
            "instagram" => Some(Self::Instagram),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveStatus {
    Active,
    Restoring,
    Restored,
}

impl ArchiveStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ArchiveStatus::Active => "active",
            ArchiveStatus::Restoring => "restoring",
            ArchiveStatus::Restored => "restored",
        }
    }

    pub fn from_str(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "active" => Ok(ArchiveStatus::Active),
            "restoring" => Ok(ArchiveStatus::Restoring),
            "restored" => Ok(ArchiveStatus::Restored),
            _ => Err(format!("Invalid archive status: {}", s)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FileAccessType {
    Download,
    View,
    Stream,
    Delete,
    Archive,
    Restore,
}

impl FileAccessType {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileAccessType::Download => "download",
            FileAccessType::View => "view",
            FileAccessType::Stream => "stream",
            FileAccessType::Delete => "delete",
            FileAccessType::Archive => "archive",
            FileAccessType::Restore => "restore",
        }
    }

    pub fn from_str(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "download" => Ok(FileAccessType::Download),
            "view" => Ok(FileAccessType::View),
            "stream" => Ok(FileAccessType::Stream),
            "delete" => Ok(FileAccessType::Delete),
            "archive" => Ok(FileAccessType::Archive),
            "restore" => Ok(FileAccessType::Restore),
            _ => Err(format!("Invalid file access type: {}", s)),
        }
    }
}

// ============================================================================
// Database Models
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub password_hash: String,
    pub username: String,
    pub tier_name: String,
    pub priority: i32,
    pub videos_processed_current_month: i32,
    pub storage_used_bytes: i64,
    pub tokens_balance: f64,
    pub is_admin: bool,
    pub admin_since: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminActionLog {
    pub id: Uuid,
    pub admin_id: Uuid,
    pub action_type: String,
    pub target_user_id: Option<Uuid>,
    pub target_resource_type: Option<String>,
    pub target_resource_id: Option<Uuid>,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub details: Option<serde_json::Value>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Video {
    pub id: Uuid,
    pub user_id: Uuid,
    pub original_filename: String,
    pub file_path: String,
    pub source: VideoSource,
    pub source_url: Option<String>,
    pub duration_seconds: Option<f64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fps: Option<f64>,
    pub file_size_bytes: i64,
    pub uploaded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub file_path: String,
    pub thumbnail_path: Option<String>,
    pub format: String, // "9:16", "16:9", "1:1"
    pub width: i32,
    pub height: i32,
    pub duration_seconds: f64,
    pub file_size_bytes: i64,
    pub fps: f64,
    pub category: Option<String>,
    pub is_active: bool,
    pub is_premium_only: bool,
    pub is_trial: bool,
    pub usage_count: i32,
    pub tokens_cost: f64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: Uuid,
    pub user_id: Uuid,
    pub video_id: Uuid,
    pub template_id: Uuid,
    pub status: JobStatus,
    pub output_path: Option<String>,
    pub error_message: Option<String>,
    pub processing_time_seconds: Option<f64>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenTransaction {
    pub id: Uuid,
    pub user_id: Uuid,
    pub amount: f64,
    pub balance_after: f64,
    pub transaction_type: String,
    pub reference_id: Option<Uuid>,
    pub reference_type: Option<String>,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
}

// ============================================================================
// Request DTOs
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub email: String,
    pub password: String,
    pub username: String,
    pub tier_name: Option<String>, // Optional, defaults to "free"
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    #[serde(alias = "username")]
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct YoutubeDownloadRequest {
    pub url: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateJobRequest {
    pub video_id: Uuid,
    #[serde(default)]
    pub template_id: Option<Uuid>, // Deprecated: use template_ids
    #[serde(default)]
    pub template_ids: Vec<Uuid>, // New: multiple templates support
}

// ============================================================================
// Response DTOs
// ============================================================================

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user: UserResponse,
}

#[derive(Debug, Serialize)]
pub struct UserResponse {
    pub id: Uuid,
    pub email: String,
    pub username: String,
    pub tier_name: String,
    pub priority: i32,
    pub videos_processed_current_month: i32,
    pub storage_used_bytes: i64,
    pub tokens_balance: f64,
    pub is_admin: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub admin_since: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl From<User> for UserResponse {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            email: user.email,
            username: user.username,
            tier_name: user.tier_name,
            priority: user.priority,
            videos_processed_current_month: user.videos_processed_current_month,
            storage_used_bytes: user.storage_used_bytes,
            tokens_balance: user.tokens_balance,
            is_admin: user.is_admin,
            admin_since: user.admin_since,
            created_at: user.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct VideoResponse {
    pub id: Uuid,
    pub original_filename: String,
    pub source: VideoSource,
    pub source_url: Option<String>,
    pub duration_seconds: Option<f64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fps: Option<f64>,
    pub file_size_bytes: i64,
    pub uploaded_at: DateTime<Utc>,
}

impl From<Video> for VideoResponse {
    fn from(video: Video) -> Self {
        Self {
            id: video.id,
            original_filename: video.original_filename,
            source: video.source,
            source_url: video.source_url,
            duration_seconds: video.duration_seconds,
            width: video.width,
            height: video.height,
            fps: video.fps,
            file_size_bytes: video.file_size_bytes,
            uploaded_at: video.uploaded_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TemplateResponse {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub file_path: String,
    pub thumbnail_path: Option<String>,
    pub format: String,
    pub width: i32,
    pub height: i32,
    pub duration_seconds: f64,
    pub file_size_bytes: i64,
    pub fps: f64,
    pub category: Option<String>,
    pub is_active: bool,
    pub is_premium_only: bool,
    pub is_trial: bool,
    pub usage_count: i32,
    pub tokens_cost: f64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<Template> for TemplateResponse {
    fn from(template: Template) -> Self {
        Self {
            id: template.id,
            name: template.name,
            description: template.description,
            file_path: template.file_path,
            thumbnail_path: template.thumbnail_path,
            format: template.format,
            width: template.width,
            height: template.height,
            duration_seconds: template.duration_seconds,
            file_size_bytes: template.file_size_bytes,
            fps: template.fps,
            category: template.category,
            is_active: template.is_active,
            is_premium_only: template.is_premium_only,
            is_trial: template.is_trial,
            usage_count: template.usage_count,
            tokens_cost: template.tokens_cost,
            created_at: template.created_at,
            updated_at: template.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct JobResponse {
    pub id: Uuid,
    pub video_id: Uuid,
    pub template_id: Uuid,
    pub status: JobStatus,
    pub output_path: Option<String>,
    pub error_message: Option<String>,
    pub processing_time_seconds: Option<f64>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl From<Job> for JobResponse {
    fn from(job: Job) -> Self {
        Self {
            id: job.id,
            video_id: job.video_id,
            template_id: job.template_id,
            status: job.status,
            output_path: job.output_path,
            error_message: job.error_message,
            processing_time_seconds: job.processing_time_seconds,
            created_at: job.created_at,
            started_at: job.started_at,
            completed_at: job.completed_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TokenTransactionResponse {
    pub id: Uuid,
    pub amount: f64,
    pub balance_after: f64,
    pub transaction_type: String,
    pub reference_id: Option<Uuid>,
    pub reference_type: Option<String>,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl From<TokenTransaction> for TokenTransactionResponse {
    fn from(tx: TokenTransaction) -> Self {
        Self {
            id: tx.id,
            amount: tx.amount,
            balance_after: tx.balance_after,
            transaction_type: tx.transaction_type,
            reference_id: tx.reference_id,
            reference_type: tx.reference_type,
            description: tx.description,
            created_at: tx.created_at,
        }
    }
}

// ============================================================================
// Error Response
// ============================================================================

#[derive(Debug, Serialize)]
pub struct ErrorResponse {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

impl ErrorResponse {
    pub fn new(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            details: None,
        }
    }

    pub fn with_details(error: impl Into<String>, details: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            details: Some(details.into()),
        }
    }
}

// ============================================================================
// JWT Claims
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,  // User ID
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub tier_name: Option<String>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub is_admin: Option<bool>,
    /// Legacy field from frontend JWT — "admin" or "user"
    #[serde(default)]
    pub role: Option<String>,
    pub exp: usize,   // Expiration time
    #[serde(default)]
    pub iat: Option<usize>,   // Issued at
}

impl Claims {
    /// Returns true if the user has admin privileges (checks both is_admin and role fields)
    pub fn has_admin_access(&self) -> bool {
        self.is_admin.unwrap_or(false) || self.role.as_deref() == Some("admin")
    }
}

// ============================================================================
// Admin DTOs
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct ChangePriorityRequest {
    pub priority: i32,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct GrantAdminRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub new_password: String,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AdminActionLogResponse {
    pub id: Uuid,
    pub admin_username: String,
    pub action_type: String,
    pub target_username: Option<String>,
    pub target_resource_type: Option<String>,
    pub target_resource_id: Option<Uuid>,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub details: Option<serde_json::Value>,
    pub ip_address: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct AdminUserListResponse {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub tier_name: String,
    pub priority: i32,
    pub is_admin: bool,
    pub admin_since: Option<DateTime<Utc>>,
    pub tokens_balance: f64,
    pub videos_processed_current_month: i32,
    pub storage_used_bytes: i64,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
    pub registration_ip: Option<String>,
    pub last_login_ip: Option<String>,
    pub utm_source: Option<String>,
    pub utm_channel: Option<String>,
}

// ============================================================================
// File Archiving and History Models
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileAccessHistory {
    pub id: Uuid,
    pub file_id: Uuid,
    pub file_type: String,
    pub file_path: String,
    pub access_type: String,
    pub user_id: Option<Uuid>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub details: Option<serde_json::Value>,
    pub accessed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchivedFile {
    pub id: Uuid,
    pub file_id: Uuid,
    pub file_type: String,
    pub user_id: Option<Uuid>,
    pub original_path: String,
    pub archive_path: String,
    pub file_size_bytes: i64,
    pub archive_size_bytes: Option<i64>,
    pub status: String,
    pub archived_by: Option<Uuid>,
    pub archive_reason: Option<String>,
    pub compressed: bool,
    pub compression_ratio: Option<f64>,
    pub archived_at: DateTime<Utc>,
    pub restored_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupSettings {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub target_type: String,
    pub delete_after_days: Option<i32>,
    pub archive_before_delete: bool,
    pub schedule_enabled: bool,
    pub schedule_cron: Option<String>,
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub max_storage_bytes: Option<i64>,
    pub keep_count: Option<i32>,
    pub filters: Option<serde_json::Value>,
    pub total_runs: i32,
    pub files_deleted_total: i32,
    pub bytes_freed_total: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// ============================================================================
// Archive DTOs
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct ArchiveFileRequest {
    pub file_id: Uuid,
    pub file_type: String,
    pub reason: Option<String>,
    pub compress: Option<bool>,
    pub expires_in_days: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct RestoreFileRequest {
    pub archive_id: Uuid,
}

#[derive(Debug, Serialize)]
pub struct ArchivedFileResponse {
    pub id: Uuid,
    pub file_id: Uuid,
    pub file_type: String,
    pub user_id: Option<Uuid>,
    pub username: Option<String>,
    pub original_path: String,
    pub archive_path: String,
    pub file_size_bytes: i64,
    pub file_size_mb: f64,
    pub archive_size_bytes: Option<i64>,
    pub status: String,
    pub archived_by: Option<Uuid>,
    pub archived_by_username: Option<String>,
    pub archive_reason: Option<String>,
    pub compressed: bool,
    pub compression_ratio: Option<f64>,
    pub archived_at: DateTime<Utc>,
    pub restored_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct FileAccessHistoryResponse {
    pub id: Uuid,
    pub file_id: Uuid,
    pub file_type: String,
    pub file_path: String,
    pub access_type: String,
    pub user_id: Option<Uuid>,
    pub username: Option<String>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub details: Option<serde_json::Value>,
    pub accessed_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateCleanupSettingRequest {
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub target_type: String,
    pub delete_after_days: Option<i32>,
    pub archive_before_delete: bool,
    pub schedule_enabled: bool,
    pub schedule_cron: Option<String>,
    pub max_storage_bytes: Option<i64>,
    pub keep_count: Option<i32>,
    pub filters: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateCleanupSettingRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub target_type: Option<String>,
    pub delete_after_days: Option<i32>,
    pub archive_before_delete: Option<bool>,
    pub schedule_enabled: Option<bool>,
    pub schedule_cron: Option<String>,
    pub max_storage_bytes: Option<i64>,
    pub keep_count: Option<i32>,
    pub filters: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct CleanupSettingsResponse {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub target_type: String,
    pub delete_after_days: Option<i32>,
    pub archive_before_delete: bool,
    pub schedule_enabled: bool,
    pub schedule_cron: Option<String>,
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub max_storage_bytes: Option<i64>,
    pub keep_count: Option<i32>,
    pub filters: Option<serde_json::Value>,
    pub total_runs: i32,
    pub files_deleted_total: i32,
    pub bytes_freed_total: i64,
    pub bytes_freed_gb: f64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<CleanupSettings> for CleanupSettingsResponse {
    fn from(settings: CleanupSettings) -> Self {
        Self {
            id: settings.id,
            name: settings.name,
            description: settings.description,
            enabled: settings.enabled,
            target_type: settings.target_type,
            delete_after_days: settings.delete_after_days,
            archive_before_delete: settings.archive_before_delete,
            schedule_enabled: settings.schedule_enabled,
            schedule_cron: settings.schedule_cron,
            next_run_at: settings.next_run_at,
            last_run_at: settings.last_run_at,
            max_storage_bytes: settings.max_storage_bytes,
            keep_count: settings.keep_count,
            filters: settings.filters,
            total_runs: settings.total_runs,
            files_deleted_total: settings.files_deleted_total,
            bytes_freed_total: settings.bytes_freed_total,
            bytes_freed_gb: settings.bytes_freed_total as f64 / (1024.0 * 1024.0 * 1024.0),
            created_at: settings.created_at,
            updated_at: settings.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ArchiveStatsResponse {
    pub total_archived_files: i64,
    pub total_archived_size_bytes: i64,
    pub total_archived_size_gb: f64,
    pub compressed_files_count: i64,
    pub average_compression_ratio: f64,
    pub expired_files_count: i64,
    pub active_files_count: i64,
    pub restored_files_count: i64,
}

// NOTE: TierLimit and TierLimitsResponse are defined in handlers/admin.rs
