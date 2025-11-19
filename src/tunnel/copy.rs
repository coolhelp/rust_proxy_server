use anyhow::Result;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tracing::warn;
use std::time::Duration;

use crate::limits::SpeedLimiter;

const BUFFER_SIZE: usize = 8 * 1024; // 8KB buffer
const READ_TIMEOUT: Duration = Duration::from_secs(45);
const WRITE_TIMEOUT: Duration = Duration::from_secs(45);

/// Buffered bidirectional copy with throttling
pub async fn buffered_tunnel(
    client: TcpStream,
    upstream: TcpStream,
    speed_limiter: Option<SpeedLimiter>,
    _key: String,
) -> Result<(u64, u64)> {
    let (mut client_read, mut client_write) = client.into_split();
    let (mut upstream_read, mut upstream_write) = upstream.into_split();

    let limiter_up = speed_limiter.clone();
    let limiter_down = speed_limiter;

    // Upstream -> Client
    let down_task = tokio::spawn(async move {
        let mut buf = vec![0u8; BUFFER_SIZE];
        let mut total = 0u64;

        loop {
            let n = match timeout(READ_TIMEOUT, upstream_read.read(&mut buf)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => n,
                Ok(Err(e)) => {
                    warn!("Upstream read error: {}", e);
                    break;
                }
                Err(_) => break, // Timeout
            };

            // Apply throttling
            if let Some(ref limiter) = limiter_down {
                if let Err(e) = limiter.until_n_ready(std::num::NonZeroU32::new(n as u32).unwrap()).await {
                    warn!("Throttle error: {:?}", e);
                    break;
                }
            }

            match timeout(WRITE_TIMEOUT, client_write.write_all(&buf[..n])).await {
                Ok(Ok(())) => total += n as u64,
                Ok(Err(e)) => {
                    warn!("Client write error: {}", e);
                    break;
                }
                Err(_) => break, // Timeout
            }
        }

        total
    });

    // Client -> Upstream
    let up_task = tokio::spawn(async move {
        let mut buf = vec![0u8; BUFFER_SIZE];
        let mut total = 0u64;

        loop {
            let n = match timeout(READ_TIMEOUT, client_read.read(&mut buf)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => n,
                Ok(Err(e)) => {
                    warn!("Client read error: {}", e);
                    break;
                }
                Err(_) => break, // Timeout
            };

            // Apply throttling
            if let Some(ref limiter) = limiter_up {
                if let Err(e) = limiter.until_n_ready(std::num::NonZeroU32::new(n as u32).unwrap()).await {
                    warn!("Throttle error: {:?}", e);
                    break;
                }
            }

            match timeout(WRITE_TIMEOUT, upstream_write.write_all(&buf[..n])).await {
                Ok(Ok(())) => total += n as u64,
                Ok(Err(e)) => {
                    warn!("Upstream write error: {}", e);
                    break;
                }
                Err(_) => break, // Timeout
            }
        }

        total
    });

    let (down_result, up_result) = tokio::join!(down_task, up_task);
    
    let bytes_down = down_result.unwrap_or(0);
    let bytes_up = up_result.unwrap_or(0);

    Ok((bytes_up, bytes_down))
}

