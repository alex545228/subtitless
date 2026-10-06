use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use sea_orm::{DatabaseConnection, EntityTrait, QueryFilter, ColumnTrait, Set, ActiveModelTrait, TransactionTrait, QueryOrder, PaginatorTrait, ConnectionTrait, Statement};
use serde::{Deserialize, Serialize};
use rust_decimal::Decimal;
use uuid::Uuid;
use chrono::NaiveDateTime;

use crate::models::Claims;

// ============ DTOs ============

#[derive(Deserialize)]
pub struct GetPaymentTransactionsRequest {
    pub user_id: Option<Uuid>,
    pub status: Option<String>, // "pending", "success", "failed", "expired", "refunded"
    pub payment_type: Option<String>, // "token_purchase", "subscription_initial", "subscription_renewal"
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub page: Option<u64>,
    pub limit: Option<u64>,
}

#[derive(Serialize)]
pub struct PaymentTransactionResponse {
    pub id: Uuid,
    pub user_id: Uuid,
    pub invoice_id: Uuid,
    pub robokassa_inv_id: i32,
    pub amount: String,
    pub currency: String,
    pub payment_type: String,
    pub status: String,
    pub metadata: Option<serde_json::Value>,
    pub created_at: String,
    pub processed_at: Option<String>,
}

#[derive(Serialize)]
pub struct PaymentTransactionsListResponse {
    pub transactions: Vec<PaymentTransactionResponse>,
    pub total: u64,
    pub page: u64,
    pub limit: u64,
}

#[derive(Deserialize)]
pub struct InitiateRefundRequest {
    pub payment_id: Uuid,
    pub reason: String,
}

#[derive(Serialize)]
pub struct InitiateRefundResponse {
    pub success: bool,
    pub message: String,
    pub refund_details: Option<RefundDetails>,
}

#[derive(Serialize)]
pub struct RefundDetails {
    pub payment_id: Uuid,
    pub user_id: Uuid,
    pub refunded_amount: String,
    pub tokens_removed: Option<String>,
    pub subscription_cancelled: bool,
}

// ============ Handlers ============

/// Get payment transactions with filters
pub async fn get_payment_transactions(
    query: web::Query<GetPaymentTransactionsRequest>,
    req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    use crate::entities::{prelude::*, *};

    let claims = req
        .extensions()
        .get::<Claims>()
        .cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| actix_web::error::ErrorBadRequest("Invalid admin id"))?;
    
    let page = query.page.unwrap_or(1).max(1);
    let limit = query.limit.unwrap_or(50).min(100);
    let offset = (page - 1) * limit;
    
    // Build query with filters
    let mut query_builder = PaymentTransactions::find();
    
    if let Some(user_id) = query.user_id {
        query_builder = query_builder.filter(payment_transactions::Column::UserId.eq(user_id));
    }
    
    if let Some(ref status) = query.status {
        query_builder = query_builder.filter(payment_transactions::Column::Status.eq(status));
    }
    
    if let Some(ref payment_type) = query.payment_type {
        query_builder = query_builder.filter(payment_transactions::Column::PaymentType.eq(payment_type));
    }
    
    if let Some(ref date_from) = query.date_from {
        if let Ok(date) = date_from.parse::<NaiveDateTime>() {
            query_builder = query_builder.filter(payment_transactions::Column::CreatedAt.gte(date));
        }
    }
    
    if let Some(ref date_to) = query.date_to {
        if let Ok(date) = date_to.parse::<NaiveDateTime>() {
            query_builder = query_builder.filter(payment_transactions::Column::CreatedAt.lte(date));
        }
    }
    
    // Get total count
    let total = query_builder.clone().count(db.as_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?;
    
    use sea_orm::QuerySelect;
    
    // Get paginated results
    let transactions = query_builder
        .order_by_desc(payment_transactions::Column::CreatedAt)
        .offset(offset)
        .limit(limit)
        .all(db.as_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?;
    
    let response_transactions: Vec<PaymentTransactionResponse> = transactions.into_iter()
        .map(|t| PaymentTransactionResponse {
            id: t.id,
            user_id: t.user_id,
            invoice_id: t.invoice_id,
            robokassa_inv_id: t.robokassa_inv_id,
            amount: t.amount.to_string(),
            currency: t.currency,
            payment_type: t.payment_type,
            status: t.status,
            metadata: t.metadata,
            created_at: t.created_at.to_string(),
            processed_at: t.processed_at.map(|d| d.to_string()),
        })
        .collect();
    
    // Log admin action
    log_admin_action(
        db.as_ref(),
        admin_id,
        "view_payment_transactions",
        Some(serde_json::json!({
            "filters": {
                "user_id": query.user_id,
                "status": query.status,
                "payment_type": query.payment_type,
            },
            "page": page,
        })),
        "INFO"
    ).await;
    
    Ok(HttpResponse::Ok().json(PaymentTransactionsListResponse {
        transactions: response_transactions,
        total,
        page,
        limit,
    }))
}

/// Initiate refund for a payment
pub async fn initiate_refund(
    req: web::Json<InitiateRefundRequest>,
    http_req: HttpRequest,
    db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    use crate::entities::{prelude::*, *};

    let claims = http_req
        .extensions()
        .get::<Claims>()
        .cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    let admin_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| actix_web::error::ErrorBadRequest("Invalid admin id"))?;
    
    // Get payment transaction
    let payment = PaymentTransactions::find_by_id(req.payment_id)
        .one(db.as_ref())
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Database error: {}", e)))?
        .ok_or_else(|| actix_web::error::ErrorNotFound("Payment not found"))?;
    
    // Check if already refunded
    if payment.status == "refunded" {
        return Err(actix_web::error::ErrorBadRequest("Payment already refunded"));
    }
    
    // Check if payment is successful
    if payment.status != "success" && payment.status != "partial_success" {
        return Err(actix_web::error::ErrorBadRequest("Can only refund successful payments"));
    }
    
    // Clone values before transaction to avoid moving
    let payment_id = req.payment_id;
    let refund_reason = req.reason.clone();
    
    // Process refund in transaction
    use sea_orm::DbErr;
    let refund_result = db.transaction::<_, RefundDetails, DbErr>(|txn| {
        Box::pin(async move {
            let payment_type = payment.payment_type.clone();
            let user_id = payment.user_id;
            let amount = payment.amount;
            
            let mut tokens_removed: Option<String> = None;
            let mut subscription_cancelled = false;
            
            match payment_type.as_str() {
                "token_purchase" => {
                    // Rollback token purchase
                    let metadata = payment.metadata.clone().unwrap_or_default();
                    let actual_tokens: Decimal = metadata.get("actual_tokens")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(Decimal::ZERO);
                    
                    if actual_tokens > Decimal::ZERO {
                        // Get user
                        let user = Users::find_by_id(user_id)
                            .one(txn)
                            .await?
                            .ok_or_else(|| DbErr::Custom("User not found".to_string()))?;
                        
                        // Check if user has enough tokens
                        if user.tokens_balance < actual_tokens {
                            return Err(DbErr::Custom(
                                format!("User has insufficient tokens ({} < {})", user.tokens_balance, actual_tokens)
                            ));
                        }
                        
                        // Deduct tokens
                        let mut user_model: users::ActiveModel = user.into();
                        let new_balance = user_model.tokens_balance.unwrap() - actual_tokens;
                        user_model.tokens_balance = Set(new_balance);
                        user_model.update(txn).await?;
                        
                        // Create token transaction
                        let token_txn = token_transactions::ActiveModel {
                            id: Set(Uuid::new_v4()),
                            user_id: Set(user_id),
                            amount: Set(-actual_tokens),
                            balance_after: Set(new_balance),
                            transaction_type: Set("refund".to_string()),
                            reference_id: Set(Some(payment.id)),
                            reference_type: Set(Some("payment".to_string())),
                            description: Set(Some(format!("Возврат средств за покупку токенов"))),
                            ..Default::default()
                        };
                        
                        token_txn.insert(txn).await.ok();
                        
                        tokens_removed = Some(actual_tokens.to_string());
                    }
                }
                
                "subscription_initial" | "subscription_renewal" => {
                    // Cancel subscription and rollback
                    let subscription = UserSubscriptions::find()
                        .filter(user_subscriptions::Column::UserId.eq(user_id))
                        .filter(user_subscriptions::Column::Status.eq("active"))
                        .one(txn)
                        .await?;
                    
                    if let Some(sub) = subscription {
                        // Cancel subscription
                        let mut sub_model: user_subscriptions::ActiveModel = sub.clone().into();
                        sub_model.status = Set("cancelled".to_string());
                        sub_model.auto_renew = Set(false);
                        sub_model.update(txn).await?;
                        
                        // Get user
                        let user = Users::find_by_id(user_id)
                            .one(txn)
                            .await?
                            .ok_or_else(|| DbErr::Custom("User not found".to_string()))?;
                        
                        // Downgrade to Free tier
                        let free_tier = TierLimits::find()
                            .filter(tier_limits::Column::TierName.eq("Free"))
                            .one(txn)
                            .await?
                            .ok_or_else(|| DbErr::Custom("Free tier not found".to_string()))?;
                        
                        let mut user_model: users::ActiveModel = user.into();
                        
                        // Remove granted tokens
                        let current_balance = user_model.tokens_balance.clone().unwrap();
                        let new_balance = (current_balance - sub.granted_tokens).max(Decimal::ZERO);
                        
                        user_model.tokens_balance = Set(new_balance);
                        user_model.tier_name = Set("Free".to_string());
                        user_model.priority = Set(free_tier.priority);
                        user_model.update(txn).await?;
                        
                        tokens_removed = Some(sub.granted_tokens.to_string());
                        subscription_cancelled = true;
                        
                        // Create notification
                        let notification = user_notifications::ActiveModel {
                            id: Set(Uuid::new_v4()),
                            user_id: Set(user_id),
                            type_: Set("subscription_refunded".to_string()),
                            message: Set(format!("Подписка {} отменена. Произведён возврат средств.", sub.tier_name)),
                            is_read: Set(false),
                            ..Default::default()
                        };
                        
                        notification.insert(txn).await.ok();
                    }
                }
                
                _ => {
                    return Err(DbErr::Custom("Unknown payment type".to_string()));
                }
            }
            
            // Update payment status to refunded
            let mut payment_model: payment_transactions::ActiveModel = payment.into();
            payment_model.status = Set("refunded".to_string());
            payment_model.update(txn).await?;
            
            Ok(RefundDetails {
                payment_id,
                user_id,
                refunded_amount: amount.to_string(),
                tokens_removed,
                subscription_cancelled,
            })
        })
    }).await
        .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Transaction failed: {}", e)))?;
    
    // Log CRITICAL admin action
    log_admin_action(
        db.as_ref(),
        admin_id,
        "initiate_refund",
        Some(serde_json::json!({
            "payment_id": payment_id,
            "reason": refund_reason,
            "refund_details": serde_json::to_value(&refund_result).unwrap(),
        })),
        "CRITICAL"
    ).await;
    
    Ok(HttpResponse::Ok().json(InitiateRefundResponse {
        success: true,
        message: "Refund processed successfully".to_string(),
        refund_details: Some(refund_result),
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
            "PAYMENT".into(),
            details_obj.into(),
        ],
    );

    if let Err(e) = db.execute(query).await {
        log::error!("Failed to log admin action: {}", e);
    }
}
