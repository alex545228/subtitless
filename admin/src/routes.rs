use actix_web::{web, HttpResponse};
use crate::handlers::{admin, admin_jobs, templates, archive, pricing, refunds, analytics, notifications, utm_labels, subscriber_analytics, fonts};
use crate::middleware::auth::AdminAuth;

pub fn configure_routes() -> impl actix_web::dev::HttpServiceFactory {
    web::scope("/admin-api")
        // Public endpoints
        .route("/health", web::get().to(admin_api_health))
        // Protected endpoints
        .service(
            web::scope("")
                .wrap(AdminAuth)
                // Auth endpoints
                .route("/me", web::get().to(admin::get_current_admin))
                // Template management
                .route("/templates/upload", web::post().to(templates::upload_template))
                .route("/templates/{id}", web::delete().to(templates::delete_template))
                .route("/templates/{id}", web::patch().to(templates::update_template))
                .route("/templates/{id}/preprocess", web::post().to(templates::reprocess_template))
                // User management
                .route("/users", web::get().to(admin::list_users))
                .route("/users/{id}", web::get().to(admin::get_user_details))
                .route("/users/{id}", web::delete().to(admin::delete_user))
                .route("/users/{id}/videos", web::get().to(admin::get_user_videos))
                .route("/users/{id}/jobs", web::get().to(admin::get_user_jobs))
                .route("/users/{id}/priority", web::post().to(admin::change_user_priority))
                .route("/users/{id}/tokens", web::post().to(admin::adjust_user_tokens))
                .route("/users/{id}/grant-admin", web::post().to(admin::grant_admin_rights))
                .route("/users/{id}/revoke-admin", web::post().to(admin::revoke_admin_rights))
                .route("/users/{id}/change-password", web::post().to(admin::change_user_password))
                .route("/users/{id}/ban", web::post().to(admin::ban_user))
                .route("/users/{id}/unban", web::post().to(admin::unban_user))
                .route("/logs", web::get().to(admin::get_admin_logs))
                .route("/stats", web::get().to(admin::get_system_stats))
                // Jobs management (view all jobs)
                .route("/jobs", web::get().to(admin_jobs::list_all_jobs))
                .route("/jobs/{id}", web::get().to(admin_jobs::get_job_details))
                .route("/jobs/{id}/resend", web::post().to(admin_jobs::resend_job))
                .route("/jobs/{id}/download/source", web::get().to(admin_jobs::download_job_source))
                .route("/jobs/{id}/download/output", web::get().to(admin_jobs::download_job_output))
                .route("/jobs/{id}", web::delete().to(admin_jobs::delete_job))
                // Archive management
                .route("/archive", web::post().to(archive::archive_file))
                .route("/archive", web::get().to(archive::list_archived_files))
                .route("/archive/restore", web::post().to(archive::restore_archived_file))
                .route("/archive/purge", web::post().to(archive::purge_old_archives))
                .route("/archive/stats", web::get().to(archive::get_archive_stats))
                .route("/archive/disk-usage", web::get().to(archive::get_disk_usage))
                .route("/archive/cache", web::post().to(archive::archive_cache_videos))
                .route("/archive/videos", web::post().to(archive::archive_user_videos))
                .route("/archive/outputs", web::post().to(archive::archive_job_outputs))
                .route("/archive/schedule", web::get().to(archive::get_archive_schedule))
                .route("/archive/schedule", web::put().to(archive::update_archive_schedule))
                .route("/archive/{id}", web::delete().to(archive::delete_archived_file))
                // File access history
                .route("/files/history", web::get().to(archive::get_file_access_history))
                // Cleanup settings
                .route("/cleanup-settings", web::get().to(archive::list_cleanup_settings))
                .route("/cleanup-settings", web::post().to(archive::create_cleanup_setting))
                .route("/cleanup-settings/{id}", web::get().to(archive::get_cleanup_setting))
                .route("/cleanup-settings/{id}", web::patch().to(archive::update_cleanup_setting))
                .route("/cleanup-settings/{id}", web::delete().to(archive::delete_cleanup_setting))
                // Tier limits management
                .route("/tier-limits", web::get().to(admin::get_tier_limits))
                .route("/tier-limits/{tier_name}", web::put().to(admin::update_tier_limit))
                // Pricing management
                .route("/pricing/tier-token-prices", web::get().to(pricing::get_all_tier_token_prices))
                .route("/pricing/tier-token-prices", web::put().to(pricing::update_tier_token_price))
                .route("/pricing/subscription-prices", web::get().to(pricing::get_all_subscription_prices))
                .route("/pricing/subscription-prices", web::put().to(pricing::update_subscription_price))
                .route("/pricing/currency-rates", web::get().to(pricing::get_all_currency_rates))
                .route("/pricing/currency-rates", web::put().to(pricing::update_currency_rate))
                .route("/pricing/service-config", web::get().to(pricing::get_all_service_configs))
                .route("/pricing/service-config", web::put().to(pricing::update_service_config))
                // Refunds & payments
                .route("/refunds/transactions", web::get().to(refunds::get_payment_transactions))
                .route("/refunds/initiate", web::post().to(refunds::initiate_refund))
                // Analytics
                .route("/analytics/payments", web::get().to(analytics::payment_analytics))
                .route("/analytics/subscriptions", web::get().to(analytics::subscription_analytics))
                .route("/analytics/conversion-funnel", web::get().to(analytics::conversion_funnel))
                // Notifications management
                .route("/notifications", web::get().to(notifications::list_notifications))
                .route("/notifications/broadcast", web::post().to(notifications::broadcast_notification))
                .route("/notifications/test-send", web::post().to(notifications::test_send_notification))
                .route("/notification-templates", web::get().to(notifications::list_notification_templates))
                .route("/notification-templates/{id}", web::put().to(notifications::update_notification_template))
                .route("/notification-channels", web::get().to(notifications::get_notification_channels))
                // UTM labels management
                .route("/utm-labels", web::get().to(utm_labels::list_utm_labels))
                .route("/utm-labels", web::post().to(utm_labels::create_utm_label))
                .route("/utm-labels/{id}", web::put().to(utm_labels::update_utm_label))
                .route("/utm-labels/{id}", web::delete().to(utm_labels::delete_utm_label))
                // Subscriber & campaign analytics (reads from analytics_db)
                .route("/analytics/subscriber-overview", web::get().to(subscriber_analytics::subscriber_overview))
                .route("/analytics/engagement-funnel", web::get().to(subscriber_analytics::engagement_funnel))
                .route("/analytics/top-campaigns", web::get().to(subscriber_analytics::top_campaigns))
                .route("/analytics/daily-timeline", web::get().to(subscriber_analytics::daily_timeline))
                .route("/analytics/subscriber", web::get().to(subscriber_analytics::subscriber_detail))
                .route("/analytics/utm-channels", web::get().to(subscriber_analytics::utm_channel_stats))
                .route("/analytics/utm-conversion", web::get().to(subscriber_analytics::utm_conversion))
                // Partitions management
                .route("/partitions", web::get().to(admin::get_partitions))
                // Font management
                .route("/fonts", web::get().to(fonts::list_fonts))
                .route("/fonts/upload", web::post().to(fonts::upload_font))
                .route("/fonts/{id}", web::delete().to(fonts::delete_font))
        )
}

async fn admin_api_health() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "status": "healthy",
        "service": "video-processing-admin",
        "version": "0.1.0"
    }))
}

/// Serve the admin panel HTML page
pub async fn admin_panel_page() -> HttpResponse {
    let html = include_str!("../static/admin.html");
    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(html)
}
