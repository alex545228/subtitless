use jsonwebtoken::{encode, decode, Header, Validation, EncodingKey, DecodingKey};
use chrono::{Utc, Duration};
use crate::models::Claims;

#[allow(dead_code)]
pub fn generate_token(
    user_id: &str,
    email: &str,
    username: &str,
    tier_name: &str,
    priority: i32,
    is_admin: bool,
    secret: &str,
    expiration_hours: i64,
) -> Result<String, jsonwebtoken::errors::Error> {
    let now = Utc::now();
    let exp = (now + Duration::hours(expiration_hours)).timestamp() as usize;
    let iat = now.timestamp() as usize;

    let claims = Claims {
        sub: user_id.to_string(),
        email: Some(email.to_string()),
        username: Some(username.to_string()),
        tier_name: Some(tier_name.to_string()),
        priority: Some(priority),
        is_admin: Some(is_admin),
        role: None,
        exp,
        iat: Some(iat),
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
}

pub fn verify_token(token: &str, secret: &str) -> Result<Claims, jsonwebtoken::errors::Error> {
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::default(),
    )
    .map(|data| data.claims)
}
