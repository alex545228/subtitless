use sqlx::{migrate::MigrateDatabase, PgPool, Postgres};
use tracing::{info, error};

pub async fn connect(database_url: &str) -> Result<PgPool, sqlx::Error> {
    // Create database if it doesn't exist
    if !Postgres::database_exists(database_url).await.unwrap_or(false) {
        info!("Creating database...");
        Postgres::create_database(database_url).await?;
    }

    // Connect to the database
    let pool = PgPool::connect(database_url).await?;
    info!("Connected to database");
    
    Ok(pool)
}

pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::Error> {
    info!("Running database migrations...");
    sqlx::migrate!("./migrations").run(pool).await?;
    info!("Database migrations completed");
    Ok(())
}