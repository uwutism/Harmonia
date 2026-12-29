pub mod api;
pub mod audio;
pub mod config;
pub mod crypto;
pub mod database;
pub mod discovery;
pub mod metadata;
pub mod models;
pub mod netdiag;
pub mod playlist_artwork;
pub mod state;
pub mod storage;
pub mod sync;
pub mod uploads;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// Handle to a running embedded Harmonia server instance.
pub struct EmbeddedServerHandle {
    pub port: u16,
    pub server_id: String,
    pub remote_urls: Vec<String>,
    host: String,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    server_handle: tokio::task::JoinHandle<()>,
    background_handles: Vec<tokio::task::JoinHandle<()>>,
    pool: sqlx::SqlitePool,
}

impl EmbeddedServerHandle {
    /// Returns the local HTTP base URL for connecting to this embedded server.
    pub fn local_url(&self) -> String {
        let connect_host = if self.host == "0.0.0.0" || self.host == "::" {
            "127.0.0.1"
        } else {
            self.host.as_str()
        };
        format!("http://{}:{}", connect_host, self.port)
    }

    /// Signals graceful shutdown, waits up to `timeout` for tasks to exit, and closes the DB pool.
    pub async fn shutdown(self, timeout: Duration) {
        let _ = self.shutdown_tx.send(true);
        let server_handle = self.server_handle;
        let background_handles = self.background_handles;
        let _ = tokio::time::timeout(timeout, async move {
            let _ = server_handle.await;
            for handle in background_handles {
                let _ = handle.await;
            }
        })
        .await;
        self.pool.close().await;
    }
}

/// Start an embedded Harmonia server using the provided configuration without touching global tracing.
pub async fn start_embedded(
    config: crate::config::Config,
) -> Result<EmbeddedServerHandle, Box<dyn std::error::Error + Send + Sync>> {
    start_embedded_with_remote(config, Vec::new()).await
}

/// Start an embedded Harmonia server bound to `config.host:config.port` (typically `127.0.0.1:8085`)
/// plus any additional non-wildcard remote interface IPs (such as the Tailscale IPv4 address).
pub async fn start_embedded_with_remote(
    config: crate::config::Config,
    remote_hosts: Vec<String>,
) -> Result<EmbeddedServerHandle, Box<dyn std::error::Error + Send + Sync>> {
    config.ensure_directories()?;

    let pool = database::connect_pool(&config.database_path).await?;
    database::run_migrations(&pool).await?;

    let host = config.host.clone();
    let state = Arc::new(state::AppState::new(config, pool.clone()));
    state.load_persisted_music_dir().await;
    let (server_id, server_name) = state.server_identity().await;
    tracing::info!(
        "Embedded server identity initialized: '{}' ({})",
        server_name,
        server_id
    );

    match database::get_revision(&state.db).await {
        Ok(rev) => {
            state.revision.store(rev, Ordering::SeqCst);
            tracing::debug!("restored library revision {}", rev);
        }
        Err(e) => tracing::warn!("could not load revision: {}", e),
    }

    let addr = format!("{}:{}", host, state.config.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    let port = listener.local_addr()?.port();

    let mut remote_listeners = Vec::new();
    let mut bound_remote_urls = Vec::new();
    for r_host in remote_hosts {
        let trimmed = r_host.trim();
        if trimmed.is_empty()
            || trimmed == host
            || trimmed == "127.0.0.1"
            || trimmed == "::1"
            || trimmed == "0.0.0.0"
            || trimmed == "::"
        {
            continue;
        }
        let r_addr = format!("{}:{}", trimmed, port);
        match tokio::net::TcpListener::bind(&r_addr).await {
            Ok(r_listener) => {
                let url = format!("http://{}:{}", trimmed, port);
                tracing::info!("Embedded Harmonia remote listener bound on {}", r_addr);
                bound_remote_urls.push(url);
                remote_listeners.push(r_listener);
            }
            Err(e) => {
                tracing::warn!(
                    "Embedded Harmonia could not bind remote listener on {}: {} (continuing with local listener)",
                    r_addr,
                    e
                );
            }
        }
    }

    let remote_urls = if bound_remote_urls.is_empty() {
        Vec::new()
    } else {
        netdiag::advertised_http_urls_with_extra(&host, port, &bound_remote_urls)
            .into_iter()
            .filter(|u| {
                !u.contains("127.0.0.1") && !u.contains("localhost") && !u.contains("[::1]")
            })
            .collect()
    };
    state.set_bound_network(port, remote_urls.clone());

    let (shutdown_tx, _shutdown_rx) = tokio::sync::watch::channel(false);
    let mut background_handles = Vec::new();

    {
        let s = state.clone();
        background_handles.push(tokio::spawn(async move {
            storage::watcher::run_scan_once(&s).await;
        }));
    }

    if let Some(handle) =
        storage::watcher::start_with_shutdown(state.clone(), shutdown_tx.subscribe())
    {
        background_handles.push(handle);
    }

    if state.config.discovery_port > 0 {
        let advertised_urls = netdiag::advertised_http_urls_with_extra(&host, port, &remote_urls);
        if let Some(handle) = discovery::start_discovery_responder_with_shutdown(
            state.clone(),
            advertised_urls,
            shutdown_tx.subscribe(),
        )
        .await
        {
            background_handles.push(handle);
        }
    }

    let app = api::router()
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            api::auth_check,
        ))
        .with_state(state.clone());

    for r_listener in remote_listeners {
        let r_app = app.clone();
        let mut r_shutdown_rx = shutdown_tx.subscribe();
        background_handles.push(tokio::spawn(async move {
            let res = axum::serve(r_listener, r_app)
                .with_graceful_shutdown(async move {
                    loop {
                        if *r_shutdown_rx.borrow() {
                            break;
                        }
                        if r_shutdown_rx.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await;
            if let Err(e) = res {
                tracing::error!("embedded remote HTTP server error: {}", e);
            }
        }));
    }

    let mut server_shutdown_rx = shutdown_tx.subscribe();
    let server_handle = tokio::spawn(async move {
        let res = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                loop {
                    if *server_shutdown_rx.borrow() {
                        break;
                    }
                    if server_shutdown_rx.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await;
        if let Err(e) = res {
            tracing::error!("embedded HTTP server error: {}", e);
        }
    });

    tracing::info!("Embedded Harmonia listening on {}:{}", host, port);

    Ok(EmbeddedServerHandle {
        port,
        server_id,
        remote_urls,
        host,
        shutdown_tx,
        server_handle,
        background_handles,
        pool,
    })
}
