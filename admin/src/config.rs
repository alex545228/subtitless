use std::env;

#[derive(Clone)]
pub struct Config {
    pub admin_host: String,
    pub admin_port: u16,
    pub database_url: String,
    pub storage_path: String,
    pub jwt_secret: String,
    pub rabbitmq_url: String,
    pub backend_internal_api_url: String,
    pub backend_internal_api_token: String,
    pub analytics_database_url: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, env::VarError> {
        Ok(Config {
            admin_host: env::var("ADMIN_HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
            admin_port: env::var("ADMIN_PORT")
                .unwrap_or_else(|_| "8002".to_string())
                .parse()
                .expect("ADMIN_PORT must be a valid port number"),
            database_url: env::var("DATABASE_URL")?,
            storage_path: env::var("STORAGE_PATH").unwrap_or_else(|_| "/app/storage".to_string()),
            jwt_secret: env::var("JWT_SECRET")?,
            rabbitmq_url: env::var("RABBITMQ_URL").unwrap_or_default(),
            backend_internal_api_url: env::var("BACKEND_INTERNAL_API_URL").unwrap_or_else(|_| "http://backend:8000".to_string()),
            backend_internal_api_token: env::var("BACKEND_INTERNAL_API_TOKEN").unwrap_or_else(|_| "dev_internal_token".to_string()),
            analytics_database_url: env::var("ANALYTICS_DATABASE_URL").ok().filter(|s| !s.is_empty()),
        })
    }
}
