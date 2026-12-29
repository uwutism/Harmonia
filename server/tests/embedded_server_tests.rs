use harmonia::config::Config;
use harmonia::start_embedded;
use std::time::Duration;
use uuid::Uuid;

#[tokio::test]
async fn embedded_server_lifecycle_and_endpoints() {
    let temp_root = std::env::temp_dir().join(format!("harmonia-embedded-test-{}", Uuid::new_v4()));
    let music_dir = temp_root.join("music");
    let data_dir = temp_root.join("data");
    let cache_dir = temp_root.join("cache");
    let logs_dir = temp_root.join("logs");
    let database_path = data_dir.join("harmonia.db");

    let config = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        server_name: Some("Embedded Test Server".to_string()),
        discovery_port: 0,
        music_dir,
        data_dir,
        cache_dir,
        logs_dir,
        database_path,
        revision_table: "sync_revision".to_string(),
        api_tokens: vec!["test-embedded-token".to_string()],
        scan_concurrency: 2,
        scan_batch_size: 50,
        watcher_debounce_ms: 200,
        watcher_retry_delay_ms: 500,
        watcher_recovery_interval_secs: 0,
    };

    let handle = start_embedded(config)
        .await
        .expect("start_embedded should succeed");

    assert!(handle.port > 0, "ephemeral port should be assigned");
    assert!(
        !handle.server_id.is_empty(),
        "server_id should be populated"
    );
    let base_url = handle.local_url();
    assert_eq!(base_url, format!("http://127.0.0.1:{}", handle.port));

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("reqwest client");

    let health_resp = client
        .get(format!("{}/api/v1/health", base_url))
        .send()
        .await
        .expect("GET /api/v1/health");
    assert_eq!(health_resp.status(), reqwest::StatusCode::OK);

    let library_resp = client
        .get(format!("{}/api/v1/library", base_url))
        .bearer_auth("test-embedded-token")
        .send()
        .await
        .expect("GET /api/v1/library");
    assert_eq!(library_resp.status(), reqwest::StatusCode::OK);

    let playlists_resp = client
        .get(format!("{}/api/v1/playlists", base_url))
        .bearer_auth("test-embedded-token")
        .send()
        .await
        .expect("GET /api/v1/playlists");
    assert_eq!(playlists_resp.status(), reqwest::StatusCode::OK);

    handle.shutdown(Duration::from_secs(5)).await;

    let post_shutdown = client
        .get(format!("{}/api/v1/health", base_url))
        .send()
        .await;
    assert!(
        post_shutdown.is_err(),
        "server should stop accepting requests after shutdown"
    );

    let _ = std::fs::remove_dir_all(&temp_root);
}
