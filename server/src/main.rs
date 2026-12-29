use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::net::TcpListener;
use tracing_subscriber::{fmt::Subscriber, util::SubscriberInitExt, EnvFilter};

mod api;
mod audio;
mod config;
mod crypto;
mod database;
mod discovery;
mod metadata;
mod models;
mod netdiag;
mod playlist_artwork;
mod state;
mod storage;
mod sync;
mod uploads;

use config::Config;
use state::AppState;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let subscriber = Subscriber::builder()
        .with_env_filter(EnvFilter::from_default_env())
        .finish();
    subscriber.init();

    let config_path = std::env::var_os("HARMONIA_CONFIG")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("config.toml"));
    let config = Config::load(&config_path)?;
    config.ensure_directories()?;

    let pool = database::connect_pool(&config.database_path).await?;
    database::run_migrations(&pool).await?;

    let host = config.bind_host().to_string();
    let port = config.port;
    let api_tokens = config.api_tokens.clone();
    let state = Arc::new(AppState::new(config, pool));
    state.set_bound_network(port, Vec::new());
    state.load_persisted_music_dir().await;
    let (server_id, server_name) = state.server_identity().await;
    tracing::info!(
        "Server identity initialized: '{}' ({})",
        server_name,
        server_id
    );

    // restore the revision counter so restarts keep monotonic revisions
    match database::get_revision(&state.db).await {
        Ok(rev) => {
            state.revision.store(rev, Ordering::SeqCst);
            tracing::info!("restored library revision {}", rev);
        }
        Err(e) => tracing::warn!("could not load revision: {}", e),
    }

    // initial scan in the background so startup stays fast on large libraries
    {
        let s = state.clone();
        tokio::spawn(async move {
            storage::watcher::run_scan_once(&s).await;
        });
    }

    // debounced filesystem monitoring for the music directory
    storage::watcher::start(state.clone());

    let advertised_urls = netdiag::advertised_http_urls(&host, port);
    discovery::start_discovery_responder(state.clone(), advertised_urls).await;

    let app = api::router().with_state(state.clone());
    let app = app.layer(axum::middleware::from_fn_with_state(state, api::auth_check));

    let addr = format!("{}:{}", host, port);
    let listener = TcpListener::bind(&addr).await?;
    tracing::info!("Harmonia listening on {}", addr);
    netdiag::log_startup_diagnostics(&host, port, &api_tokens);

    axum::serve(listener, app).await?;

    Ok(())
}
