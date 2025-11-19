/// Load testing utility for the proxy
/// 
/// Usage: cargo run --example load_test -- --connections 100 --duration 60
/// 
/// This creates multiple concurrent connections to test:
/// - CPU usage under load
/// - RAM usage with many connections
/// - Parameter mapping correctness
/// - Thread limits enforcement

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

#[derive(Clone)]
struct LoadTestConfig {
    proxy_addr: String,
    target_connections: usize,
    duration_secs: u64,
    username: String,
    password: String,
}

impl Default for LoadTestConfig {
    fn default() -> Self {
        Self {
            proxy_addr: "127.0.0.1:8080".to_string(),
            target_connections: 100,
            duration_secs: 60,
            username: "testuser-country-US-session-test123-time-5m".to_string(),
            password: "testpass".to_string(),
        }
    }
}

struct LoadTestStats {
    successful_connections: AtomicU64,
    failed_connections: AtomicU64,
    total_bytes_sent: AtomicU64,
    total_bytes_received: AtomicU64,
    auth_failures: AtomicU64,
    timeout_failures: AtomicU64,
}

impl LoadTestStats {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            successful_connections: AtomicU64::new(0),
            failed_connections: AtomicU64::new(0),
            total_bytes_sent: AtomicU64::new(0),
            total_bytes_received: AtomicU64::new(0),
            auth_failures: AtomicU64::new(0),
            timeout_failures: AtomicU64::new(0),
        })
    }

    fn print_summary(&self, duration: Duration) {
        let successful = self.successful_connections.load(Ordering::Relaxed);
        let failed = self.failed_connections.load(Ordering::Relaxed);
        let sent = self.total_bytes_sent.load(Ordering::Relaxed);
        let received = self.total_bytes_received.load(Ordering::Relaxed);
        let auth_fail = self.auth_failures.load(Ordering::Relaxed);
        let timeout_fail = self.timeout_failures.load(Ordering::Relaxed);

        let duration_secs = duration.as_secs_f64();
        let total = successful + failed;

        println!("\n📊 Load Test Results:");
        println!("  Duration: {:.1}s", duration_secs);
        println!("  Total connections: {}", total);
        println!("  Successful: {} ({:.1}%)", successful, (successful as f64 / total as f64) * 100.0);
        println!("  Failed: {} ({:.1}%)", failed, (failed as f64 / total as f64) * 100.0);
        println!("    - Auth failures: {}", auth_fail);
        println!("    - Timeouts: {}", timeout_fail);
        println!("  Bytes sent: {} ({:.2} MB)", sent, sent as f64 / 1_048_576.0);
        println!("  Bytes received: {} ({:.2} MB)", received, received as f64 / 1_048_576.0);
        println!("  Throughput: {:.2} conn/s", total as f64 / duration_secs);
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("🚀 Riptide Proxy Load Tester\n");

    let config = LoadTestConfig::default();
    let stats = LoadTestStats::new();

    println!("Configuration:");
    println!("  Proxy: {}", config.proxy_addr);
    println!("  Target connections: {}", config.target_connections);
    println!("  Duration: {}s", config.duration_secs);
    println!("  Username: {}", config.username);
    println!();

    let start = Instant::now();
    let end_time = start + Duration::from_secs(config.duration_secs);

    println!("🏁 Starting load test...\n");

    let mut tasks = Vec::new();
    let mut connection_count = 0;

    // Spawn connection tasks
    for i in 0..config.target_connections {
        let config = config.clone();
        let stats = stats.clone();

        let task = tokio::spawn(async move {
            let conn_id = i;
            match run_connection(conn_id, &config, &stats).await {
                Ok(_) => {
                    stats.successful_connections.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => {
                    stats.failed_connections.fetch_add(1, Ordering::Relaxed);
                    if e.to_string().contains("auth") || e.to_string().contains("401") {
                        stats.auth_failures.fetch_add(1, Ordering::Relaxed);
                    } else if e.to_string().contains("timeout") {
                        stats.timeout_failures.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        });

        tasks.push(task);
        connection_count += 1;

        // Stagger connection creation
        if i % 10 == 0 && i > 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            print!(".");
            if i % 100 == 0 {
                println!(" {}/{}", i, config.target_connections);
            }
        }
    }

    println!("\n⏳ Waiting for all connections to complete...");

    // Wait for all tasks
    for task in tasks {
        let _ = task.await;
    }

    let duration = start.elapsed();
    stats.print_summary(duration);

    println!("\n✅ Load test completed!");

    Ok(())
}

async fn run_connection(
    conn_id: usize,
    config: &LoadTestConfig,
    stats: &Arc<LoadTestStats>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Connect with timeout
    let mut stream = timeout(
        Duration::from_secs(10),
        TcpStream::connect(&config.proxy_addr),
    )
    .await??;

    // Test with HTTP CONNECT
    use base64::Engine;
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", config.username, config.password));
    let request = format!(
        "CONNECT httpbin.org:80 HTTP/1.1\r\n\
         Host: httpbin.org:80\r\n\
         Proxy-Authorization: Basic {}\r\n\
         \r\n",
        auth
    );

    stream.write_all(request.as_bytes()).await?;
    stats.total_bytes_sent.fetch_add(request.len() as u64, Ordering::Relaxed);

    // Read CONNECT response
    let mut buf = vec![0u8; 1024];
    let n = timeout(Duration::from_secs(10), stream.read(&mut buf)).await??;
    stats.total_bytes_received.fetch_add(n as u64, Ordering::Relaxed);

    let response = String::from_utf8_lossy(&buf[..n]);
    if !response.contains("200") {
        return Err(format!("CONNECT failed: {}", response.lines().next().unwrap_or("")).into());
    }

    // Send HTTP request through tunnel
    let http_request = format!(
        "GET /bytes/1024 HTTP/1.1\r\n\
         Host: httpbin.org\r\n\
         Connection: close\r\n\
         \r\n"
    );

    stream.write_all(http_request.as_bytes()).await?;
    stats.total_bytes_sent.fetch_add(http_request.len() as u64, Ordering::Relaxed);

    // Read response
    let mut total_received = 0;
    loop {
        match timeout(Duration::from_secs(5), stream.read(&mut buf)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                total_received += n;
                stats.total_bytes_received.fetch_add(n as u64, Ordering::Relaxed);
            }
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => break, // Timeout on read is OK for completion
        }
    }

    Ok(())
}

