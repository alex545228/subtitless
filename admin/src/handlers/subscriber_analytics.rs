// ── Subscriber & Campaign analytics (reads from analytics_db) ───────────
//
// These endpoints query the ANALYTICS database (separate from the main DB).
// If ANALYTICS_DATABASE_URL is not configured, they return 503.

use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::models::Claims;

// ── Shared guard: analytics pool might not be available ─────────────────

/// Wrapper type to distinguish analytics pool from main pool in actix DI.
#[allow(dead_code)]
pub struct AnalyticsPool(pub PgPool);

// ── Request / Response DTOs ─────────────────────────────────────────────

#[derive(Deserialize)]
pub struct DateRangeQuery {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
}

#[derive(Deserialize)]
pub struct EmailQuery {
    pub email: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct PaginatedQuery {
    pub page: Option<i64>,
    pub per_page: Option<i64>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct ChannelQuery {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub utm_source: Option<String>,
}

// ── Overview report ─────────────────────────────────────────────────────

/// GET /admin-api/analytics/subscriber-overview
pub async fn subscriber_overview(
    req: HttpRequest,
    pool: Option<web::Data<PgPool>>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let claims = req.extensions().get::<Claims>().cloned();
    if claims.is_none() {
        return HttpResponse::Unauthorized().json(serde_json::json!({"error": "Unauthorized"}));
    }

    // We need the analytics pool. Since we register it as second PgPool,
    // let's try to use it. If the main pool and analytics pool are separate,
    // we identify by the connection URL. For now, we rely on app_data ordering.
    let _pool = match pool {
        Some(p) => p.get_ref().clone(),
        None => return HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "Analytics database not configured"
        })),
    };

    // Try to query analytics tables — if they don't exist, the error will be caught
    let date_from = query.date_from.as_deref().unwrap_or("2020-01-01");
    let date_to = query.date_to.as_deref().unwrap_or("2099-12-31");

    let result = sqlx::query_as::<_, (i64, i64, i64)>(
        r#"
        SELECT
            (SELECT COUNT(*) FROM subscribers) AS total_subscribers,
            (SELECT COUNT(*) FROM subscribers WHERE subscribed = true) AS active_subscribers,
            (SELECT COUNT(*) FROM webhook_events WHERE received_at BETWEEN $1::timestamptz AND $2::timestamptz) AS total_events
        "#,
    )
    .bind(date_from)
    .bind(date_to)
    .fetch_optional(&_pool)
    .await;

    match result {
        Ok(Some((total, active, events))) => {
            // Events by type
            let events_by_type = sqlx::query_as::<_, (String, i64)>(
                "SELECT event_type::text, COUNT(*) as cnt FROM webhook_events WHERE received_at BETWEEN $1::timestamptz AND $2::timestamptz GROUP BY event_type ORDER BY cnt DESC",
            )
            .bind(date_from)
            .bind(date_to)
            .fetch_all(&_pool)
            .await
            .unwrap_or_default();

            HttpResponse::Ok().json(serde_json::json!({
                "total_subscribers": total,
                "active_subscribers": active,
                "total_events": events,
                "events_by_type": events_by_type.into_iter().map(|(t, c)| {
                    serde_json::json!({"event_type": t, "count": c})
                }).collect::<Vec<_>>(),
                "period": {"from": date_from, "to": date_to}
            }))
        }
        Ok(None) => HttpResponse::Ok().json(serde_json::json!({
            "total_subscribers": 0,
            "active_subscribers": 0,
            "total_events": 0,
            "events_by_type": []
        })),
        Err(e) => {
            tracing::error!("Analytics query error: {}", e);
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("Analytics query failed: {}", e)
            }))
        }
    }
}

// ── Engagement funnel ───────────────────────────────────────────────────

/// GET /admin-api/analytics/engagement-funnel
pub async fn engagement_funnel(
    req: HttpRequest,
    pool: Option<web::Data<PgPool>>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let claims = req.extensions().get::<Claims>().cloned();
    if claims.is_none() {
        return HttpResponse::Unauthorized().json(serde_json::json!({"error": "Unauthorized"}));
    }

    let _pool = match pool {
        Some(p) => p.get_ref().clone(),
        None => return HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "Analytics database not configured"
        })),
    };

    let date_from = query.date_from.as_deref().unwrap_or("2020-01-01");
    let date_to = query.date_to.as_deref().unwrap_or("2099-12-31");

    let result = sqlx::query_as::<_, (i64, i64, i64, i64)>(
        r#"
        SELECT
            (SELECT COUNT(*) FROM webhook_events WHERE event_type = 'delivery' AND received_at BETWEEN $1::timestamptz AND $2::timestamptz),
            (SELECT COUNT(*) FROM webhook_events WHERE event_type = 'message_open' AND received_at BETWEEN $1::timestamptz AND $2::timestamptz),
            (SELECT COUNT(*) FROM webhook_events WHERE event_type = 'link_click' AND received_at BETWEEN $1::timestamptz AND $2::timestamptz),
            (SELECT COUNT(*) FROM webhook_events WHERE event_type = 'unsubscribe' AND received_at BETWEEN $1::timestamptz AND $2::timestamptz)
        "#,
    )
    .bind(date_from)
    .bind(date_to)
    .fetch_one(&_pool)
    .await;

    match result {
        Ok((delivered, opened, clicked, unsub)) => {
            let d = (delivered as f64).max(1.0);
            HttpResponse::Ok().json(serde_json::json!({
                "delivered": delivered,
                "opened": opened,
                "clicked": clicked,
                "unsubscribed": unsub,
                "open_rate": format!("{:.2}", opened as f64 / d * 100.0),
                "click_through_rate": format!("{:.2}", clicked as f64 / d * 100.0),
                "unsubscribe_rate": format!("{:.2}", unsub as f64 / d * 100.0),
            }))
        }
        Err(e) => {
            tracing::error!("Analytics funnel error: {}", e);
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("Analytics query failed: {}", e)
            }))
        }
    }
}

// ── Top campaigns ───────────────────────────────────────────────────────

/// GET /admin-api/analytics/top-campaigns
pub async fn top_campaigns(
    req: HttpRequest,
    pool: Option<web::Data<PgPool>>,
    query: web::Query<PaginatedQuery>,
) -> HttpResponse {
    let claims = req.extensions().get::<Claims>().cloned();
    if claims.is_none() {
        return HttpResponse::Unauthorized().json(serde_json::json!({"error": "Unauthorized"}));
    }

    let _pool = match pool {
        Some(p) => p.get_ref().clone(),
        None => return HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "Analytics database not configured"
        })),
    };

    let limit = query.per_page.unwrap_or(20);

    let rows = sqlx::query_as::<_, (String, i32, i32, i32, i32, i32)>(
        "SELECT issue_id, total_deliveries, total_opens, total_clicks, unique_opens, unique_clicks FROM campaign_stats ORDER BY total_deliveries DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&_pool)
    .await;

    match rows {
        Ok(campaigns) => {
            let data: Vec<_> = campaigns.into_iter().map(|(id, del, opens, clicks, uopens, uclicks)| {
                let d = (del as f64).max(1.0);
                serde_json::json!({
                    "issue_id": id,
                    "total_deliveries": del,
                    "total_opens": opens,
                    "total_clicks": clicks,
                    "unique_opens": uopens,
                    "unique_clicks": uclicks,
                    "open_rate": format!("{:.2}%", opens as f64 / d * 100.0),
                    "click_rate": format!("{:.2}%", clicks as f64 / d * 100.0),
                })
            }).collect();
            HttpResponse::Ok().json(serde_json::json!({"campaigns": data}))
        }
        Err(e) => {
            tracing::error!("Analytics campaigns error: {}", e);
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("Analytics query failed: {}", e)
            }))
        }
    }
}

// ── Daily timeline ──────────────────────────────────────────────────────

/// GET /admin-api/analytics/daily-timeline
pub async fn daily_timeline(
    req: HttpRequest,
    pool: Option<web::Data<PgPool>>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let claims = req.extensions().get::<Claims>().cloned();
    if claims.is_none() {
        return HttpResponse::Unauthorized().json(serde_json::json!({"error": "Unauthorized"}));
    }

    let _pool = match pool {
        Some(p) => p.get_ref().clone(),
        None => return HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "Analytics database not configured"
        })),
    };

    let date_from = query.date_from.as_deref().unwrap_or("2020-01-01");
    let date_to = query.date_to.as_deref().unwrap_or("2099-12-31");

    let rows = sqlx::query_as::<_, (String, String, i64)>(
        r#"
        SELECT
            to_char(received_at, 'YYYY-MM-DD') AS date,
            event_type::text,
            COUNT(*)
        FROM webhook_events
        WHERE received_at BETWEEN $1::timestamptz AND $2::timestamptz
        GROUP BY date, event_type
        ORDER BY date, event_type
        "#,
    )
    .bind(date_from)
    .bind(date_to)
    .fetch_all(&_pool)
    .await;

    match rows {
        Ok(points) => {
            let data: Vec<_> = points.into_iter().map(|(date, event_type, count)| {
                serde_json::json!({"date": date, "event_type": event_type, "count": count})
            }).collect();
            HttpResponse::Ok().json(serde_json::json!({"timeline": data}))
        }
        Err(e) => {
            tracing::error!("Analytics timeline error: {}", e);
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("Analytics query failed: {}", e)
            }))
        }
    }
}

// ── Subscriber detail ───────────────────────────────────────────────────

/// GET /admin-api/analytics/subscriber?email=...
pub async fn subscriber_detail(
    req: HttpRequest,
    pool: Option<web::Data<PgPool>>,
    query: web::Query<EmailQuery>,
) -> HttpResponse {
    let claims = req.extensions().get::<Claims>().cloned();
    if claims.is_none() {
        return HttpResponse::Unauthorized().json(serde_json::json!({"error": "Unauthorized"}));
    }

    let _pool = match pool {
        Some(p) => p.get_ref().clone(),
        None => return HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "Analytics database not configured"
        })),
    };

    // Get subscriber + stats
    let sub = sqlx::query_as::<_, (Uuid, String, Option<String>, String, bool, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>(
        "SELECT id, email, external_id, source, subscribed, first_seen_at, last_seen_at FROM subscribers WHERE email = $1",
    )
    .bind(&query.email)
    .fetch_optional(&_pool)
    .await;

    match sub {
        Ok(Some((id, email, ext_id, source, subscribed, first_seen, last_seen))) => {
            // Get stats
            let stats = sqlx::query_as::<_, (i32, i32, i32, i32, i32, i32, i32, i32, i32)>(
                "SELECT total_deliveries, total_opens, total_clicks, total_unsubscribes, total_resubscribes, total_form_fills, total_confirmations, total_landing_opens, total_tracker_hits FROM subscriber_stats WHERE subscriber_id = $1",
            )
            .bind(id)
            .fetch_optional(&_pool)
            .await
            .unwrap_or(None);

            // Recent events
            let events = sqlx::query_as::<_, (i64, String, Option<String>, serde_json::Value, chrono::DateTime<chrono::Utc>)>(
                "SELECT id, event_type::text, issue_id, payload, received_at FROM webhook_events WHERE email = $1 ORDER BY received_at DESC LIMIT 50",
            )
            .bind(&query.email)
            .fetch_all(&_pool)
            .await
            .unwrap_or_default();

            let stats_json = stats.map(|(del, opens, clicks, unsub, resub, forms, confirms, landings, trackers)| {
                serde_json::json!({
                    "total_deliveries": del,
                    "total_opens": opens,
                    "total_clicks": clicks,
                    "total_unsubscribes": unsub,
                    "total_resubscribes": resub,
                    "total_form_fills": forms,
                    "total_confirmations": confirms,
                    "total_landing_opens": landings,
                    "total_tracker_hits": trackers,
                })
            }).unwrap_or(serde_json::json!(null));

            let events_json: Vec<_> = events.into_iter().map(|(id, et, issue, payload, ts)| {
                serde_json::json!({
                    "id": id,
                    "event_type": et,
                    "issue_id": issue,
                    "payload": payload,
                    "received_at": ts.to_rfc3339(),
                })
            }).collect();

            HttpResponse::Ok().json(serde_json::json!({
                "subscriber": {
                    "id": id,
                    "email": email,
                    "external_id": ext_id,
                    "source": source,
                    "subscribed": subscribed,
                    "first_seen_at": first_seen.to_rfc3339(),
                    "last_seen_at": last_seen.to_rfc3339(),
                },
                "stats": stats_json,
                "recent_events": events_json,
            }))
        }
        Ok(None) => HttpResponse::NotFound().json(serde_json::json!({"error": "Subscriber not found"})),
        Err(e) => {
            tracing::error!("Analytics subscriber error: {}", e);
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("Analytics query failed: {}", e)
            }))
        }
    }
}

// ── UTM channel analytics (joins main DB users with analytics events) ───
// This reads from the MAIN database's users table for UTM data
// and correlates with analytics DB subscriber data.

/// GET /admin-api/analytics/utm-channels
/// Returns user counts grouped by UTM source/medium, correlated with email engagement.
pub async fn utm_channel_stats(
    req: HttpRequest,
    main_pool: web::Data<PgPool>,
    query: web::Query<ChannelQuery>,
) -> HttpResponse {
    let claims = req.extensions().get::<Claims>().cloned();
    if claims.is_none() {
        return HttpResponse::Unauthorized().json(serde_json::json!({"error": "Unauthorized"}));
    }

    let date_from = query.date_from.as_deref().unwrap_or("2020-01-01");
    let date_to = query.date_to.as_deref().unwrap_or("2099-12-31");

    // Query main DB for UTM channel breakdown
    let channels = sqlx::query_as::<_, (Option<String>, Option<String>, Option<String>, i64)>(
        r#"
        SELECT
            utm_source,
            utm_medium,
            utm_campaign,
            COUNT(*) as user_count
        FROM users
        WHERE created_at BETWEEN $1::timestamptz AND $2::timestamptz
        GROUP BY utm_source, utm_medium, utm_campaign
        ORDER BY user_count DESC
        LIMIT 100
        "#,
    )
    .bind(date_from)
    .bind(date_to)
    .fetch_all(main_pool.get_ref())
    .await;

    match channels {
        Ok(rows) => {
            let data: Vec<_> = rows.into_iter().map(|(source, medium, campaign, count)| {
                serde_json::json!({
                    "utm_source": source.unwrap_or_else(|| "direct".to_string()),
                    "utm_medium": medium.unwrap_or_else(|| "—".to_string()),
                    "utm_campaign": campaign.unwrap_or_else(|| "—".to_string()),
                    "user_count": count,
                })
            }).collect();
            HttpResponse::Ok().json(serde_json::json!({"channels": data}))
        }
        Err(e) => {
            tracing::error!("UTM channels query error: {}", e);
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("Query failed: {}", e)
            }))
        }
    }
}

// ── UTM → subscription conversion ──────────────────────────────────────

/// GET /admin-api/analytics/utm-conversion
/// Shows which UTM channels convert to paid subscriptions.
pub async fn utm_conversion(
    req: HttpRequest,
    main_pool: web::Data<PgPool>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let claims = req.extensions().get::<Claims>().cloned();
    if claims.is_none() {
        return HttpResponse::Unauthorized().json(serde_json::json!({"error": "Unauthorized"}));
    }

    let date_from = query.date_from.as_deref().unwrap_or("2020-01-01");
    let date_to = query.date_to.as_deref().unwrap_or("2099-12-31");

    let result = sqlx::query_as::<_, (Option<String>, i64, i64, i64)>(
        r#"
        SELECT
            u.utm_source,
            COUNT(DISTINCT u.id) AS total_users,
            COUNT(DISTINCT CASE WHEN us.id IS NOT NULL THEN u.id END) AS subscribed_users,
            COUNT(DISTINCT CASE WHEN pt.id IS NOT NULL AND pt.status = 'completed' THEN u.id END) AS paid_users
        FROM users u
        LEFT JOIN user_subscriptions us ON us.user_id = u.id AND us.is_active = true
        LEFT JOIN payment_transactions pt ON pt.user_id = u.id AND pt.status = 'completed'
        WHERE u.created_at BETWEEN $1::timestamptz AND $2::timestamptz
        GROUP BY u.utm_source
        ORDER BY total_users DESC
        "#,
    )
    .bind(date_from)
    .bind(date_to)
    .fetch_all(main_pool.get_ref())
    .await;

    match result {
        Ok(rows) => {
            let data: Vec<_> = rows.into_iter().map(|(source, total, subbed, paid)| {
                let t = (total as f64).max(1.0);
                serde_json::json!({
                    "utm_source": source.unwrap_or_else(|| "direct".to_string()),
                    "total_users": total,
                    "subscribed_users": subbed,
                    "paid_users": paid,
                    "subscription_rate": format!("{:.1}%", subbed as f64 / t * 100.0),
                    "payment_rate": format!("{:.1}%", paid as f64 / t * 100.0),
                })
            }).collect();
            HttpResponse::Ok().json(serde_json::json!({"conversion": data}))
        }
        Err(e) => {
            tracing::error!("UTM conversion query error: {}", e);
            HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("Query failed: {}", e)
            }))
        }
    }
}
