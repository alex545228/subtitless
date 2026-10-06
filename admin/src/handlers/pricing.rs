use actix_web::{web, HttpResponse, HttpRequest, HttpMessage};
use sea_orm::{DatabaseConnection, Statement, ConnectionTrait};
use serde::Deserialize;
use uuid::Uuid;

use crate::models::{Claims, ErrorResponse};

// ============ DTOs ============

#[derive(Deserialize)]
pub struct UpdateTierTokenPriceRequest {
    pub tier_name: String,
    pub token_price_rub: String,
}

#[derive(Deserialize)]
pub struct UpdateSubscriptionPriceRequest {
    pub tier_name: String,
    pub billing_period: String,
    pub prices: serde_json::Value,
}

#[derive(Deserialize)]
pub struct UpdateCurrencyRateRequest {
    pub currency_code: String,
    pub rate_to_rub: String,
    pub is_active: bool,
}

#[derive(Deserialize)]
pub struct UpdateServiceConfigRequest {
    pub key: String,
    pub value: String,
}

// ============ Tier Token Prices ============
// Tables tier_token_prices, subscription_prices, currency_rates, service_config
// may not exist yet. All handlers return empty arrays or stub responses gracefully.

pub async fn get_all_tier_token_prices(
    req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    // Table does not exist yet — return empty
    Ok(HttpResponse::Ok().json(serde_json::json!([])))
}

pub async fn update_tier_token_price(
    _req: web::Json<UpdateTierTokenPriceRequest>,
    http_req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = http_req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    Ok(HttpResponse::Ok().json(serde_json::json!({"message": "Pricing tables not yet configured"})))
}

// ============ Subscription Prices ============

pub async fn get_all_subscription_prices(
    req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    Ok(HttpResponse::Ok().json(serde_json::json!([])))
}

pub async fn update_subscription_price(
    _req: web::Json<UpdateSubscriptionPriceRequest>,
    http_req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = http_req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    Ok(HttpResponse::Ok().json(serde_json::json!({"message": "Pricing tables not yet configured"})))
}

// ============ Currency Rates ============

pub async fn get_all_currency_rates(
    req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    Ok(HttpResponse::Ok().json(serde_json::json!([])))
}

pub async fn update_currency_rate(
    _req: web::Json<UpdateCurrencyRateRequest>,
    http_req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = http_req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    Ok(HttpResponse::Ok().json(serde_json::json!({"message": "Currency tables not yet configured"})))
}

// ============ Service Config ============

pub async fn get_all_service_configs(
    req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    Ok(HttpResponse::Ok().json(serde_json::json!([])))
}

pub async fn update_service_config(
    _req: web::Json<UpdateServiceConfigRequest>,
    http_req: HttpRequest,
    _db: web::Data<DatabaseConnection>,
) -> Result<HttpResponse, actix_web::Error> {
    let _claims = http_req.extensions().get::<Claims>().cloned()
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unauthorized"))?;
    Ok(HttpResponse::Ok().json(serde_json::json!({"message": "Config tables not yet configured"})))
}
