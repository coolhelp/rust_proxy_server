pub mod copy;

#[cfg(all(target_os = "linux", feature = "io_uring"))]
pub mod io_uring_tunnel;

use anyhow::Result;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::net::TcpStream;
use tracing::debug;

#[cfg(all(target_os = "linux", feature = "io_uring"))]
use tracing::warn;

use crate::limits::SpeedLimiter;

/// Global statistics for tunnel paths
pub static IO_URING_BYTES: AtomicU64 = AtomicU64::new(0);
pub static COPY_PATH_BYTES: AtomicU64 = AtomicU64::new(0);
pub static IO_URING_TUNNELS: AtomicU64 = AtomicU64::new(0);
pub static COPY_PATH_TUNNELS: AtomicU64 = AtomicU64::new(0);
pub static IO_URING_FALLBACKS: AtomicU64 = AtomicU64::new(0);

pub struct TunnelStats {
    pub io_uring_bytes: u64,
    pub copy_path_bytes: u64,
    pub io_uring_tunnels: u64,
    pub copy_path_tunnels: u64,
    pub io_uring_fallbacks: u64,
}

impl TunnelStats {
    pub fn global() -> Self {
        Self {
            io_uring_bytes: IO_URING_BYTES.load(Ordering::Relaxed),
            copy_path_bytes: COPY_PATH_BYTES.load(Ordering::Relaxed),
            io_uring_tunnels: IO_URING_TUNNELS.load(Ordering::Relaxed),
            copy_path_tunnels: COPY_PATH_TUNNELS.load(Ordering::Relaxed),
            io_uring_fallbacks: IO_URING_FALLBACKS.load(Ordering::Relaxed),
        }
    }

    pub fn io_uring_percentage(&self) -> f64 {
        let total = self.io_uring_bytes + self.copy_path_bytes;
        if total == 0 {
            0.0
        } else {
            (self.io_uring_bytes as f64 / total as f64) * 100.0
        }
    }
}

/// Tunnel data between client and upstream
pub async fn tunnel_data(
    client: TcpStream,
    upstream: TcpStream,
    speed_limiter: Option<SpeedLimiter>,
    key: String,
) -> Result<(u64, u64)> {
    // Try io_uring path on Linux if available
    #[cfg(all(target_os = "linux", feature = "io_uring"))]
    {
        match io_uring_tunnel::try_io_uring_tunnel(client, upstream, speed_limiter.clone(), key.clone()).await {
            Ok((bytes_up, bytes_down)) => {
                IO_URING_BYTES.fetch_add(bytes_up + bytes_down, Ordering::Relaxed);
                IO_URING_TUNNELS.fetch_add(1, Ordering::Relaxed);
                debug!("io_uring tunnel completed: up={} down={}", bytes_up, bytes_down);
                return Ok((bytes_up, bytes_down));
            }
            Err(e) => {
                warn!("io_uring tunnel failed, falling back to copy path: {}", e);
                IO_URING_FALLBACKS.fetch_add(1, Ordering::Relaxed);
                // Fall through to copy path
            }
        }
    }

    // Fallback to buffered copy path
    let (bytes_up, bytes_down) = copy::buffered_tunnel(client, upstream, speed_limiter, key).await?;
    COPY_PATH_BYTES.fetch_add(bytes_up + bytes_down, Ordering::Relaxed);
    COPY_PATH_TUNNELS.fetch_add(1, Ordering::Relaxed);
    debug!("Copy path tunnel completed: up={} down={}", bytes_up, bytes_down);
    
    Ok((bytes_up, bytes_down))
}

