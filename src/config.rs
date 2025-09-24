use serde::Deserialize;
use std::env;

#[derive(Clone, Debug, Deserialize)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub database_url: String,
    pub rabbitmq_url: String,
    pub uploads_dir: String,
    pub output_dir: String,
    pub temp_dir: String,
    pub fonts_dir: String,
    pub max_file_size: usize,
}

impl Config {
    pub fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        dotenvy::dotenv().ok();

        Ok(Config {
            host: env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
            port: env::var("PORT")
                .unwrap_or_else(|_| "3000".to_string())
                .parse()?,
            database_url: env::var("DATABASE_URL")
                .unwrap_or_else(|_| "postgres://postgres:password@localhost/subtitless".to_string()),
            rabbitmq_url: env::var("RABBITMQ_URL")
                .unwrap_or_else(|_| "amqp://subtitless:subtitless123@rabbitmq:5672/subtitless".to_string()),
            uploads_dir: env::var("UPLOADS_DIR")
                .unwrap_or_else(|_| "uploads".to_string()),
            output_dir: env::var("OUTPUT_DIR")
                .unwrap_or_else(|_| "output".to_string()),
            temp_dir: env::var("TEMP_DIR")
                .unwrap_or_else(|_| "temp".to_string()),
            fonts_dir: env::var("FONTS_DIR")
                .unwrap_or_else(|_| "fonts".to_string()),
            max_file_size: env::var("MAX_FILE_SIZE")
                .unwrap_or_else(|_| "1073741824".to_string()) // 1GB default
                .parse()?,
        })
    }
}