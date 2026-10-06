use actix_web::{web, App, HttpServer};
use sea_orm::Database;
use sqlx::PgPool;
use tracing::info;
use tracing_subscriber;

mod config;
mod routes;
mod middleware;
mod models;
mod handlers;
mod entities;
mod utils;

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    println!("=== ADMIN STARTING ===");
    println!("Step 1: Initializing tracing...");
    
    // Initialize tracing
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_target(false)
        .init();

    println!("Step 2: Loading .env...");
    dotenv::dotenv().ok();
    
    println!("Step 3: Tracing initialized, loading config...");

    info!("Starting Video Processing Admin Panel...");

    println!("Step 4: Parsing config from environment...");
    let config = match config::Config::from_env() {
        Ok(cfg) => {
            println!("Config loaded successfully: host={}, port={}", cfg.admin_host, cfg.admin_port);
            cfg
        }
        Err(e) => {
            eprintln!("FATAL: Failed to load configuration: {}", e);
            std::process::exit(1);
        }
    };
    
    println!("Step 5: Connecting to database at {}...", config.database_url);
    
    // Connect to database
    let db = match Database::connect(&config.database_url).await {
        Ok(connection) => {
            println!("SeaORM Database connected successfully");
            connection
        }
        Err(e) => {
            eprintln!("FATAL: Failed to connect to database with SeaORM: {}", e);
            std::process::exit(1);
        }
    };
    info!("Database connected");
    
    println!("Step 6: Creating PgPool for sqlx...");
    // Also create PgPool for sqlx-based handlers (archive.rs)
    let pool = match PgPool::connect(&config.database_url).await {
        Ok(p) => {
            println!("PgPool created successfully");
            p
        }
        Err(e) => {
            eprintln!("FATAL: Failed to create PgPool: {}", e);
            std::process::exit(1);
        }
    };
    
    println!("Step 7: Database connections ready");

    // Connect to RabbitMQ
    println!("Step 7b: Connecting to RabbitMQ...");
    let rabbitmq = match utils::rabbitmq::RabbitMQClient::new(&config.rabbitmq_url).await {
        Ok(client) => {
            println!("RabbitMQ connected successfully");
            client
        }
        Err(e) => {
            eprintln!("WARNING: Failed to connect to RabbitMQ: {}. Job resend will not work.", e);
            // Create a disconnected client — it will retry on first use
            utils::rabbitmq::RabbitMQClient::new_disconnected(&config.rabbitmq_url)
        }
    };

    let host = config.admin_host.clone();
    let port = config.admin_port;

    // Connect to analytics database (optional, separate DB)
    let analytics_pool: Option<PgPool> = if let Some(ref analytics_url) = config.analytics_database_url {
        println!("Step 8a: Connecting to analytics database...");
        match PgPool::connect(analytics_url).await {
            Ok(p) => {
                // Run analytics migrations
                let migration_sql = include_str!("../../analytics/migrations/001_create_analytics_tables.sql");
                if let Err(e) = sqlx::raw_sql(migration_sql).execute(&p).await {
                    eprintln!("WARNING: Analytics migration failed: {}. Tables may already exist.", e);
                }
                println!("Analytics database connected");
                Some(p)
            }
            Err(e) => {
                eprintln!("WARNING: Failed to connect to analytics database: {}. Analytics reports disabled.", e);
                None
            }
        }
    } else {
        println!("Step 8a: ANALYTICS_DATABASE_URL not set — analytics reports disabled");
        None
    };

    println!("Step 8: Starting HTTP server on {}:{}...", host, port);
    info!("Admin Panel listening on {}:{}", host, port);

    HttpServer::new(move || {
        println!("Creating new App instance...");
        let mut app = App::new()
            .wrap(actix_cors::Cors::permissive())
            .app_data(web::Data::new(db.clone()))
            .app_data(web::Data::new(pool.clone()))
            .app_data(web::Data::new(config.clone()))
            .app_data(web::Data::new(rabbitmq.clone()))
            .route("/health", web::get().to(|| async { "OK" }))
            // Serve admin panel HTML page
            .route("/admin", web::get().to(routes::admin_panel_page))
            .route("/admin/", web::get().to(routes::admin_panel_page))
            // Serve admin static files
            .service(actix_files::Files::new("/admin-static", "./static").show_files_listing());

        if let Some(ref ap) = analytics_pool {
            app = app.app_data(web::Data::new(ap.clone()));
        }

        app.service(routes::configure_routes())
    })
    .bind((host.as_str(), port))?
    .run()
    .await
}
