mod config;
mod limits;
mod protocol;
mod proxy;
mod tunnel;
mod upstream;

use anyhow::Result;
use proxy::ProxyServer;
use std::sync::Arc;
use tracing::{info, Level};
use tracing_subscriber::FmtSubscriber;

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize logging
    let subscriber = FmtSubscriber::builder()
        .with_max_level(Level::INFO)
        .with_target(false)
        .with_thread_ids(true)
        .json()
        .finish();

    tracing::subscriber::set_global_default(subscriber)
        .expect("Failed to set tracing subscriber");

    info!("🚀 Riptide Proxy Server starting...");

    // Load configuration
    let config_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "test_config.json".to_string());

    info!("Loading config from: {}", config_path);
    let config = config::Config::from_file(&config_path)?;

    info!("Configuration loaded successfully");
    info!("  Node: {}", config.server.node_name);
    info!("  Update interval: {}s", config.server.update_interval);
    info!("  Source IPs: {:?}", config.server.source_ips);
    info!("  Upstream providers: {}", config.upstream.len());

    // Create proxy server
    let server = Arc::new(ProxyServer::new(config));

    // Setup example limits for testing
    setup_test_limits(server.limits());

    // Start statistics reporter
    let server_clone = server.clone();
    tokio::spawn(async move {
        statistics_reporter(server_clone).await;
    });

    // Start cache cleanup task
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(120)).await;
            // server.upstream_selector.cleanup_cache(); // Would need to expose this
        }
    });

    info!("✅ Proxy server initialized, starting listeners...");

    // Start server
    server.start().await?;

    Ok(())
}

fn setup_test_limits(limits: Arc<limits::LimitsManager>) {
    // Example user with limits
    let test_key = "userpass:testuser:testpass:residential:proxy".to_string();
    
    // 10 concurrent connections
    limits.set_thread_limit(test_key.clone(), 10);
    
    // 50 Mbps speed limit
    limits.set_speed_limit(test_key.clone(), 50.0);
    
    // 10 GB bandwidth quota
    limits.set_bandwidth_limit(test_key.clone(), 10 * 1024 * 1024 * 1024);

    info!("📊 Test limits configured for key: {}", test_key);
}

async fn statistics_reporter(_server: Arc<ProxyServer>) {
    loop {
        tokio::time::sleep(tokio::time::Duration::from_secs(30)).await;

        let stats = tunnel::TunnelStats::global();

        info!("📈 Tunnel Statistics:");
        info!("  io_uring bytes: {} ({:.1}%)", stats.io_uring_bytes, stats.io_uring_percentage());
        info!("  copy path bytes: {}", stats.copy_path_bytes);
        info!("  io_uring tunnels: {}", stats.io_uring_tunnels);
        info!("  copy path tunnels: {}", stats.copy_path_tunnels);
        info!("  io_uring fallbacks: {}", stats.io_uring_fallbacks);
    }
}

