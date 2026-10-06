use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use sea_orm::{DatabaseConnection, Statement, FromQueryResult, ConnectionTrait};
use serde::{Deserialize, Serialize};
use rust_decimal::Decimal;
use uuid::Uuid;
use chrono::NaiveDateTime;

use crate::models::Claims;

// ============ DTOs ============

#[derive(Deserialize)]
pub struct AnalyticsRequest {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
}

#[derive(Serialize)]
pub struct PaymentAnalyticsResponse {
    pub total_revenue: String,
    pub revenue_by_currency: Vec<RevenueByCurrency>,
    pub revenue_by_payment_type: Vec<RevenueByType>,
    pub total_transactions: u64,
    pub success_rate: String,
    pub average_transaction: String,
    pub conversion_rate: String,
}

#[derive(Serialize, FromQueryResult)]
pub struct RevenueByCurrency {
    pub currency: String,
    pub total: Decimal,
}

#[derive(Serialize, FromQueryResult)]
pub struct RevenueByType {
    pub payment_type: String,
    pub total: Decimal,
    pub count: i64,
}

#[derive(Serialize)]
pub struct SubscriptionAnalyticsResponse {
    pub total_active_subscriptions: i64,
    pub subscriptions_by_tier: Vec<SubscriptionsByTier>,
    pub monthly_recurring_revenue: String,
    pub annual_recurring_revenue: String,
    pub churn_rate: String,
    pub new_subscriptions: i64,
    pub cancelled_subscriptions: i64,
    pub renewal_success_rate: String,
}

#[derive(Serialize, FromQueryResult)]
pub struct SubscriptionsByTier {
    pub tier_name: String,
    pub count: i64,
}

#[derive(Serialize)]
pub struct ConversionFunnelResponse {
    pub initiated_payments: i64,
    pub completed_payments: i64,
    pub conversion_rate: String,
    pub funnel_stages: Vec<FunnelStage>,
}

#[derive(Serialize, FromQueryResult)]
pub struct FunnelStage {
    pub status: String,
    pub count: i64,
}

// ============ Handlers ============

/// Get payment analytics
pub async fn payment_analytics(
    query: web::Query<AnalyticsRequest>,
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let claims = req
        .extensions()
        .get::<Claims>()
        .cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| actix_web::error::ErrorBadRequest("Invalid admin id"))?;

    let date_from = query.date_from.clone()
        .and_then(|s| s.parse::<NaiveDateTime>().ok())
        .unwrap_or_else(|| chrono::Utc::now().naive_utc() - chrono::Duration::days(30));
    
    let date_to = query.date_to.clone()
        .and_then(|s| s.parse::<NaiveDateTime>().ok())
        .unwrap_or_else(|| chrono::Utc::now().naive_utc());
    
    // Query 1: Revenue by currency
    let revenue_by_currency_query = r#"
        SELECT currency, SUM(amount) as total
        FROM payment_transactions
        WHERE status IN ('success', 'partial_success')
        AND created_at >= $1 AND created_at <= $2
        GROUP BY currency
    "#;
    
    let revenue_by_currency = RevenueByCurrency::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            revenue_by_currency_query,
            vec![date_from.into(), date_to.into()],
        )
    )
    .all(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?;
    
    // Calculate total revenue in RUB equivalent
    let total_revenue: Decimal = revenue_by_currency.iter()
        .map(|r| r.total)
        .sum();
    
    // Query 2: Revenue by payment type
    let revenue_by_type_query = r#"
        SELECT payment_type, SUM(amount) as total, COUNT(*) as count
        FROM payment_transactions
        WHERE status IN ('success', 'partial_success')
        AND created_at >= $1 AND created_at <= $2
        GROUP BY payment_type
    "#;
    
    let revenue_by_payment_type = RevenueByType::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            revenue_by_type_query,
            vec![date_from.into(), date_to.into()],
        )
    )
    .all(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?;
    
    // Query 3: Total transactions and success rate
    let stats_query = r#"
        SELECT 
            COUNT(*) as total_transactions,
            COUNT(CASE WHEN status IN ('success', 'partial_success') THEN 1 END) as successful_transactions,
            AVG(CASE WHEN status IN ('success', 'partial_success') THEN amount ELSE NULL END) as avg_transaction
        FROM payment_transactions
        WHERE created_at >= $1 AND created_at <= $2
    "#;
    
    #[derive(FromQueryResult)]
    struct Stats {
        total_transactions: i64,
        successful_transactions: i64,
        avg_transaction: Option<Decimal>,
    }
    
    let stats = Stats::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            stats_query,
            vec![date_from.into(), date_to.into()],
        )
    )
    .one(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?
    .unwrap_or(Stats {
        total_transactions: 0,
        successful_transactions: 0,
        avg_transaction: None,
    });
    
    let success_rate = if stats.total_transactions > 0 {
        stats.successful_transactions as f64 / stats.total_transactions as f64 * 100.0
    } else {
        0.0
    };
    
    // Query 4: Conversion rate (initiated -> completed)
    let conversion_query = r#"
        SELECT 
            COUNT(CASE WHEN status = 'pending' THEN 1 END) as initiated,
            COUNT(CASE WHEN status IN ('success', 'partial_success') THEN 1 END) as completed
        FROM payment_transactions
        WHERE created_at >= $1 AND created_at <= $2
    "#;
    
    #[derive(FromQueryResult)]
    struct Conversion {
        initiated: i64,
        completed: i64,
    }
    
    let conversion = Conversion::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            conversion_query,
            vec![date_from.into(), date_to.into()],
        )
    )
    .one(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?
    .unwrap_or(Conversion { initiated: 0, completed: 0 });
    
    let conversion_rate = if conversion.initiated > 0 {
        conversion.completed as f64 / conversion.initiated as f64 * 100.0
    } else {
        0.0
    };
    
    // Log admin action
    log_admin_action(
        db.as_ref(),
        admin_id,
        "view_payment_analytics",
        Some(serde_json::json!({
            "date_from": date_from.to_string(),
            "date_to": date_to.to_string(),
        })),
        "INFO"
    ).await;
    
    Ok(HttpResponse::Ok().json(PaymentAnalyticsResponse {
        total_revenue: total_revenue.to_string(),
        revenue_by_currency,
        revenue_by_payment_type,
        total_transactions: stats.total_transactions as u64,
        success_rate: format!("{:.2}%", success_rate),
        average_transaction: stats.avg_transaction.unwrap_or(Decimal::ZERO).to_string(),
        conversion_rate: format!("{:.2}%", conversion_rate),
    }))
}

/// Get subscription analytics
pub async fn subscription_analytics(
    query: web::Query<AnalyticsRequest>,
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let claims = req
        .extensions()
        .get::<Claims>()
        .cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| actix_web::error::ErrorBadRequest("Invalid admin id"))?;

    let date_from = query.date_from.clone()
        .and_then(|s| s.parse::<NaiveDateTime>().ok())
        .unwrap_or_else(|| chrono::Utc::now().naive_utc() - chrono::Duration::days(30));
    
    let date_to = query.date_to.clone()
        .and_then(|s| s.parse::<NaiveDateTime>().ok())
        .unwrap_or_else(|| chrono::Utc::now().naive_utc());
    
    // Query 1: Active subscriptions by tier
    let subscriptions_by_tier_query = r#"
        SELECT tier_name, COUNT(*) as count
        FROM user_subscriptions
        WHERE status = 'active'
        GROUP BY tier_name
    "#;
    
    let subscriptions_by_tier = SubscriptionsByTier::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            subscriptions_by_tier_query,
            vec![],
        )
    )
    .all(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?;
    
    let total_active: i64 = subscriptions_by_tier.iter().map(|s| s.count).sum();
    
    // Query 2: MRR and ARR calculation
    let mrr_query = r#"
        SELECT 
            SUM(CASE WHEN tsp.billing_period = 'monthly' THEN (tsp.prices->>'RUB')::numeric ELSE 0 END) as mrr_monthly,
            SUM(CASE WHEN tsp.billing_period = 'yearly' THEN (tsp.prices->>'RUB')::numeric / 12 ELSE 0 END) as mrr_yearly
        FROM user_subscriptions us
        JOIN tier_subscription_prices tsp ON us.tier_name = tsp.tier_name
        WHERE us.status = 'active'
    "#;
    
    #[derive(FromQueryResult)]
    struct MRR {
        mrr_monthly: Option<Decimal>,
        mrr_yearly: Option<Decimal>,
    }
    
    let mrr = MRR::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            mrr_query,
            vec![],
        )
    )
    .one(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?
    .unwrap_or(MRR { mrr_monthly: None, mrr_yearly: None });
    
    let monthly_recurring_revenue = mrr.mrr_monthly.unwrap_or(Decimal::ZERO) + mrr.mrr_yearly.unwrap_or(Decimal::ZERO);
    let annual_recurring_revenue = monthly_recurring_revenue * Decimal::from(12);
    
    // Query 3: New and cancelled subscriptions in period
    let subscription_changes_query = r#"
        SELECT 
            COUNT(CASE WHEN status = 'active' AND started_at >= $1 AND started_at <= $2 THEN 1 END) as new_subs,
            COUNT(CASE WHEN status = 'cancelled' AND updated_at >= $1 AND updated_at <= $2 THEN 1 END) as cancelled_subs
        FROM user_subscriptions
    "#;
    
    #[derive(FromQueryResult)]
    struct SubChanges {
        new_subs: i64,
        cancelled_subs: i64,
    }
    
    let sub_changes = SubChanges::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            subscription_changes_query,
            vec![date_from.into(), date_to.into()],
        )
    )
    .one(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?
    .unwrap_or(SubChanges { new_subs: 0, cancelled_subs: 0 });
    
    // Calculate churn rate
    let churn_rate = if total_active > 0 {
        sub_changes.cancelled_subs as f64 / total_active as f64 * 100.0
    } else {
        0.0
    };
    
    // Query 4: Renewal success rate
    let renewal_query = r#"
        SELECT 
            COUNT(CASE WHEN status = 'success' AND payment_type = 'subscription_renewal' THEN 1 END) as successful_renewals,
            COUNT(CASE WHEN status = 'failed' AND payment_type = 'subscription_renewal' THEN 1 END) as failed_renewals
        FROM payment_transactions
        WHERE created_at >= $1 AND created_at <= $2
    "#;
    
    #[derive(FromQueryResult)]
    struct Renewals {
        successful_renewals: i64,
        failed_renewals: i64,
    }
    
    let renewals = Renewals::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            renewal_query,
            vec![date_from.into(), date_to.into()],
        )
    )
    .one(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?
    .unwrap_or(Renewals { successful_renewals: 0, failed_renewals: 0 });
    
    let total_renewal_attempts = renewals.successful_renewals + renewals.failed_renewals;
    let renewal_success_rate = if total_renewal_attempts > 0 {
        renewals.successful_renewals as f64 / total_renewal_attempts as f64 * 100.0
    } else {
        100.0
    };
    
    // Log admin action
    log_admin_action(
        db.as_ref(),
        admin_id,
        "view_subscription_analytics",
        Some(serde_json::json!({
            "date_from": date_from.to_string(),
            "date_to": date_to.to_string(),
        })),
        "INFO"
    ).await;
    
    Ok(HttpResponse::Ok().json(SubscriptionAnalyticsResponse {
        total_active_subscriptions: total_active,
        subscriptions_by_tier,
        monthly_recurring_revenue: monthly_recurring_revenue.to_string(),
        annual_recurring_revenue: annual_recurring_revenue.to_string(),
        churn_rate: format!("{:.2}%", churn_rate),
        new_subscriptions: sub_changes.new_subs,
        cancelled_subscriptions: sub_changes.cancelled_subs,
        renewal_success_rate: format!("{:.2}%", renewal_success_rate),
    }))
}

/// Get conversion funnel analytics
pub async fn conversion_funnel(
    query: web::Query<AnalyticsRequest>,
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let claims = req
        .extensions()
        .get::<Claims>()
        .cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| actix_web::error::ErrorBadRequest("Invalid admin id"))?;

    let date_from = query.date_from.clone()
        .and_then(|s| s.parse::<NaiveDateTime>().ok())
        .unwrap_or_else(|| chrono::Utc::now().naive_utc() - chrono::Duration::days(30));
    
    let date_to = query.date_to.clone()
        .and_then(|s| s.parse::<NaiveDateTime>().ok())
        .unwrap_or_else(|| chrono::Utc::now().naive_utc());
    
    // Query: Funnel stages
    let funnel_query = r#"
        SELECT status, COUNT(*) as count
        FROM payment_transactions
        WHERE created_at >= $1 AND created_at <= $2
        GROUP BY status
        ORDER BY 
            CASE status
                WHEN 'pending' THEN 1
                WHEN 'success' THEN 2
                WHEN 'partial_success' THEN 3
                WHEN 'failed' THEN 4
                WHEN 'expired' THEN 5
                WHEN 'refunded' THEN 6
                ELSE 7
            END
    "#;
    
    let funnel_stages = FunnelStage::find_by_statement(
        Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            funnel_query,
            vec![date_from.into(), date_to.into()],
        )
    )
    .all(db.as_ref())
    .await
    .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?;
    
    let initiated_payments = funnel_stages.iter()
        .map(|s| s.count)
        .sum();
    
    let completed_payments = funnel_stages.iter()
        .filter(|s| s.status == "success" || s.status == "partial_success")
        .map(|s| s.count)
        .sum();
    
    let conversion_rate = if initiated_payments > 0 {
        completed_payments as f64 / initiated_payments as f64 * 100.0
    } else {
        0.0
    };
    
    // Log admin action
    log_admin_action(
        db.as_ref(),
        admin_id,
        "view_conversion_funnel",
        Some(serde_json::json!({
            "date_from": date_from.to_string(),
            "date_to": date_to.to_string(),
        })),
        "INFO"
    ).await;
    
    Ok(HttpResponse::Ok().json(ConversionFunnelResponse {
        initiated_payments,
        completed_payments,
        conversion_rate: format!("{:.2}%", conversion_rate),
        funnel_stages,
    }))
}

// ============ Helper Functions ============

/// Log admin action to admin_actions table
async fn log_admin_action(
    db: &DatabaseConnection,
    admin_id: Uuid,
    action_type: &str,
    details: Option<serde_json::Value>,
    severity: &str,
) {
    let mut details_obj = details.unwrap_or_else(|| serde_json::json!({}));
    if let serde_json::Value::Object(ref mut map) = details_obj {
        map.insert("severity".to_string(), serde_json::Value::String(severity.to_string()));
    }

    let query = Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        r#"
        INSERT INTO admin_action_logs (admin_id, action_type, target_resource_type, details)
        VALUES ($1, $2, $3, $4)
        "#,
        vec![
            admin_id.into(),
            action_type.into(),
            "ANALYTICS".into(),
            details_obj.into(),
        ],
    );

    if let Err(e) = db.execute(query).await {
        log::error!("Failed to log admin action: {}", e);
    }
}
