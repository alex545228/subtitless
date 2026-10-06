use actix_web::{
    dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform},
    Error, HttpMessage,
};
use futures::future::LocalBoxFuture;
use sqlx::{PgPool, Row};
use std::future::{ready, Ready};
use std::rc::Rc;
use crate::models::Claims;
use crate::utils::jwt;
use crate::config::Config;

/// Валидатор RS256/JWKS токенов Identity (план §10, шаг 3) - `None`, если
/// `IDENTITY_JWKS_URL` не задан. Без встроенного HS256-фолбека: формат
/// локальных legacy-токенов несовместим с `platform_auth::Claims`, поэтому
/// legacy-путь ведётся отдельно, существующим кодом ниже.
fn identity_validator() -> Option<&'static platform_auth::JwksValidator> {
    static VALIDATOR: std::sync::OnceLock<Option<platform_auth::JwksValidator>> = std::sync::OnceLock::new();
    VALIDATOR
        .get_or_init(|| {
            std::env::var("IDENTITY_JWKS_URL")
                .ok()
                .filter(|v| !v.is_empty())
                .map(|url| platform_auth::JwksValidator::new(url, std::time::Duration::from_secs(600)))
        })
        .as_ref()
}

/// Переходный период (план §10, шаг 3) - по умолчанию включено.
fn legacy_jwt_enabled() -> bool {
    std::env::var("LEGACY_JWT_ENABLED")
        .map(|v| v != "false" && v != "0")
        .unwrap_or(true)
}

/// Сначала RS256/JWKS (Identity), при неудаче - legacy HS256, если разрешён.
/// RS256-токен несёт `identity.users.id`, а не локальный `user_id` и не
/// admin-флаг - после успешной валидации нужен обратный поиск локальной строки
/// `users` по `identity_sub`, из неё же и берётся `is_admin`/`tier_name` для
/// `Claims`, которые ждут остальные хендлеры этого приложения.
async fn resolve_claims(token: &str, secret: &str, pool: Option<&PgPool>) -> Result<Claims, Error> {
    if let (Some(validator), Some(pool)) = (identity_validator(), pool) {
        if let Ok(identity_claims) = validator.validate(token).await {
            let row = sqlx::query(
                "SELECT id, email, username, tier_name, priority, is_admin FROM users WHERE identity_sub = $1",
            )
            .bind(identity_claims.sub)
            .fetch_optional(pool)
            .await
            .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Auth lookup failed: {e}")))?;

            return match row {
                Some(row) => Ok(Claims {
                    sub: row.get::<uuid::Uuid, _>("id").to_string(),
                    email: row.get("email"),
                    username: row.get("username"),
                    tier_name: row.get("tier_name"),
                    priority: row.get("priority"),
                    is_admin: row.get("is_admin"),
                    role: None,
                    exp: identity_claims.exp,
                    iat: Some(identity_claims.iat),
                }),
                None => Err(actix_web::error::ErrorUnauthorized("Account not linked yet")),
            };
        }
    }

    if !legacy_jwt_enabled() {
        return Err(actix_web::error::ErrorUnauthorized("Invalid token"));
    }

    let claims = jwt::verify_token(token, secret)
        .map_err(|e| actix_web::error::ErrorUnauthorized(format!("Invalid token: {e}")))?;
    with_privileges_from_db(claims, pool).await
}

/// Admin rights come from `users`, never from the token (audit S-02): a token
/// stays valid after a demotion or ban until it expires, and its claims are
/// only as trustworthy as the signing secret. Without a database nobody is admin.
async fn with_privileges_from_db(mut claims: Claims, pool: Option<&PgPool>) -> Result<Claims, Error> {
    claims.is_admin = None;
    claims.role = None;
    let Some(pool) = pool else { return Ok(claims) };

    let user_id = uuid::Uuid::parse_str(&claims.sub)
        .map_err(|_| actix_web::error::ErrorUnauthorized("Invalid token subject"))?;
    let row = sqlx::query("SELECT is_admin, role FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| actix_web::error::ErrorInternalServerError(format!("Auth lookup failed: {e}")))?
        .ok_or_else(|| actix_web::error::ErrorUnauthorized("Unknown user"))?;

    claims.is_admin = row.get::<Option<bool>, _>("is_admin");
    claims.role = row.get::<Option<String>, _>("role");
    Ok(claims)
}

fn token_from_request(req: &ServiceRequest) -> Option<String> {
    if let Some(header_value) = req.headers().get("Authorization") {
        if let Ok(s) = header_value.to_str() {
            if let Some(token) = s.strip_prefix("Bearer ") {
                return Some(token.to_string());
            }
        }
    }
    req.cookie("access_token").map(|c| c.value().to_string())
}

#[allow(dead_code)]
pub struct JwtAuth;

impl<S, B> Transform<S, ServiceRequest> for JwtAuth
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type InitError = ();
    type Transform = JwtAuthMiddleware<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(JwtAuthMiddleware { service: Rc::new(service) }))
    }
}

#[allow(dead_code)]
pub struct JwtAuthMiddleware<S> {
    service: Rc<S>,
}

impl<S, B> Service<ServiceRequest> for JwtAuthMiddleware<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    forward_ready!(service);

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let Some(token) = token_from_request(&req) else {
            return Box::pin(async move {
                Err(actix_web::error::ErrorUnauthorized("Missing or invalid token"))
            });
        };

        let Some(config) = req.app_data::<actix_web::web::Data<Config>>().cloned() else {
            return Box::pin(async move {
                Err(actix_web::error::ErrorInternalServerError("Configuration not available"))
            });
        };
        let pool = req.app_data::<actix_web::web::Data<PgPool>>().map(|d| d.get_ref().clone());
        let secret = config.jwt_secret.clone();
        let service = self.service.clone();

        Box::pin(async move {
            let claims = resolve_claims(&token, &secret, pool.as_ref()).await?;
            req.extensions_mut().insert(claims);
            service.call(req).await
        })
    }
}

// Helper extension trait to extract claims from request
#[allow(dead_code)]
pub trait ClaimsExt {
    fn claims(&self) -> Option<Claims>;
}

impl ClaimsExt for actix_web::HttpRequest {
    fn claims(&self) -> Option<Claims> {
        self.extensions().get::<Claims>().cloned()
    }
}

// Admin-only middleware
pub struct AdminAuth;

impl<S, B> Transform<S, ServiceRequest> for AdminAuth
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type InitError = ();
    type Transform = AdminAuthMiddleware<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(AdminAuthMiddleware { service: Rc::new(service) }))
    }
}

pub struct AdminAuthMiddleware<S> {
    service: Rc<S>,
}

impl<S, B> Service<ServiceRequest> for AdminAuthMiddleware<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    forward_ready!(service);

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let Some(token) = token_from_request(&req) else {
            return Box::pin(async move {
                Err(actix_web::error::ErrorUnauthorized("Missing or invalid Authorization header"))
            });
        };

        let Some(config) = req.app_data::<actix_web::web::Data<Config>>().cloned() else {
            return Box::pin(async move {
                Err(actix_web::error::ErrorInternalServerError("Configuration not available"))
            });
        };
        let pool = req.app_data::<actix_web::web::Data<PgPool>>().map(|d| d.get_ref().clone());
        let secret = config.jwt_secret.clone();
        let service = self.service.clone();

        Box::pin(async move {
            let claims = resolve_claims(&token, &secret, pool.as_ref()).await?;
            if !claims.has_admin_access() {
                return Err(actix_web::error::ErrorForbidden("Admin access required"));
            }
            req.extensions_mut().insert(claims);
            service.call(req).await
        })
    }
}
