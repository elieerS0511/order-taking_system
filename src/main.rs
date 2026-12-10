mod audit;
mod auth;
mod config;
mod error;
mod format;
mod roles;
mod routes;
mod seed;
mod services;
mod state;
mod web;

use std::sync::Arc;

use axum::http::header;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::RwLock;
use tower_http::{
    catch_panic::CatchPanicLayer, compression::CompressionLayer, services::ServeDir,
    set_header::SetResponseHeaderLayer, trace::TraceLayer,
};

use crate::{
    config::Config,
    error::AppError,
    state::{AppState, Settings},
};

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "comandera=info,tower_http=warn,sqlx=warn".into()),
        )
        .init();

    if let Err(err) = run().await {
        tracing::error!("{err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = Config::from_env()?;
    let timezone = std::env::var("DB_TIMEZONE").unwrap_or_else(|_| "America/Caracas".into());
    if !timezone
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
    {
        return Err("DB_TIMEZONE inválida".into());
    }

    tracing::info!("conectando a la base de datos");
    let pool = PgPoolOptions::new()
        .max_connections(cfg.max_connections)
        .after_connect(move |conn, _meta| {
            let tz = timezone.clone();
            Box::pin(async move {
                sqlx::query("select set_config('TimeZone', $1, false)")
                    .bind(&tz)
                    .execute(&mut *conn)
                    .await?;
                Ok(())
            })
        })
        .connect(&cfg.database_url)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    tracing::info!("migraciones aplicadas");

    let settings = Settings::load(&pool).await?;
    let state = AppState {
        db: pool,
        cfg: Arc::new(cfg.clone()),
        settings: Arc::new(RwLock::new(settings)),
    };

    seed::bootstrap(&state).await?;

    let app = routes::router(state.clone())
        .nest_service("/static", ServeDir::new("static"))
        .fallback(not_found)
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            header::HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_FRAME_OPTIONS,
            header::HeaderValue::from_static("SAMEORIGIN"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            header::HeaderValue::from_static("same-origin"),
        ))
        .layer(CompressionLayer::new())
        .layer(CatchPanicLayer::new())
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&cfg.bind_addr).await?;
    tracing::info!("Comandera escuchando en http://{}", cfg.bind_addr);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn not_found() -> AppError {
    AppError::NotFound("la página")
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("no se pudo escuchar Ctrl+C");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("no se pudo escuchar SIGTERM")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("apagando servidor");
}
