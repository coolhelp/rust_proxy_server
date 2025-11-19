use dashmap::DashMap;
use governor::{Quota, RateLimiter as GovernorLimiter};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicI64, AtomicI32, Ordering};
use std::sync::Arc;
use tracing::{debug, warn};

/// Per-user concurrency (thread) limiter
#[derive(Debug)]
pub struct ThreadLimiter {
    current: AtomicI32,
    max: i32,
}

impl ThreadLimiter {
    pub fn new(max: i32) -> Self {
        Self {
            current: AtomicI32::new(0),
            max,
        }
    }

    /// Try to increment the counter. Returns true if allowed.
    pub fn try_acquire(&self) -> bool {
        let mut current = self.current.load(Ordering::Relaxed);
        loop {
            if current >= self.max {
                return false;
            }
            match self.current.compare_exchange_weak(
                current,
                current + 1,
                Ordering::SeqCst,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    /// Release one thread slot
    pub fn release(&self) {
        self.current.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn current(&self) -> i32 {
        self.current.load(Ordering::Relaxed)
    }

    pub fn max(&self) -> i32 {
        self.max
    }
}

/// Per-user bandwidth quota tracker
#[derive(Debug)]
pub struct BandwidthTracker {
    used: AtomicI64,
    max: i64,
}

impl BandwidthTracker {
    pub fn new(max: i64) -> Self {
        Self {
            used: AtomicI64::new(0),
            max,
        }
    }

    /// Add bytes to the counter. Returns remaining quota.
    pub fn add_bytes(&self, bytes: i64) -> i64 {
        let new_used = self.used.fetch_add(bytes, Ordering::SeqCst) + bytes;
        self.max - new_used
    }

    /// Check if quota is exhausted
    pub fn is_exhausted(&self) -> bool {
        self.used.load(Ordering::Relaxed) >= self.max
    }

    pub fn used(&self) -> i64 {
        self.used.load(Ordering::Relaxed)
    }

    pub fn remaining(&self) -> i64 {
        (self.max - self.used.load(Ordering::Relaxed)).max(0)
    }
}

/// Per-user throughput (speed) limiter using token bucket
pub type SpeedLimiter = Arc<GovernorLimiter<
    governor::state::NotKeyed,
    governor::state::InMemoryState,
    governor::clock::DefaultClock,
>>;

/// Global limits manager
pub struct LimitsManager {
    thread_limiters: DashMap<String, Arc<ThreadLimiter>>,
    speed_limiters: DashMap<String, SpeedLimiter>,
    bandwidth_trackers: DashMap<String, Arc<BandwidthTracker>>,
}

impl LimitsManager {
    pub fn new() -> Self {
        Self {
            thread_limiters: DashMap::new(),
            speed_limiters: DashMap::new(),
            bandwidth_trackers: DashMap::new(),
        }
    }

    /// Set thread limit for a key
    pub fn set_thread_limit(&self, key: String, max_threads: i32) {
        let limiter = Arc::new(ThreadLimiter::new(max_threads));
        self.thread_limiters.insert(key, limiter);
    }

    /// Set speed limit for a key (in Mbps)
    /// Converts to MB/s via /8.3 and applies 0.95 safety factor
    pub fn set_speed_limit(&self, key: String, max_throughput_mbps: f64) {
        // Convert Mbps to bytes per second: Mbps / 8.3 * 1024 * 1024 * 0.95
        let bytes_per_sec = (max_throughput_mbps / 8.3 * 1024.0 * 1024.0 * 0.95) as u64;
        
        if bytes_per_sec == 0 {
            warn!("Speed limit for {} is 0, skipping", key);
            return;
        }

        // Burst size: 8KB to match buffer size
        let burst_size = NonZeroU32::new(8 * 1024).unwrap();
        
        // Create quota - ensure bytes_per_sec fits in u32
        let bytes_per_sec_u32 = (bytes_per_sec as u32).max(1);
        let quota = Quota::per_second(NonZeroU32::new(bytes_per_sec_u32).unwrap())
            .allow_burst(burst_size);
        
        let limiter = Arc::new(GovernorLimiter::direct(quota));
        
        debug!("Set speed limit for {}: {} Mbps ({} bytes/s)", key, max_throughput_mbps, bytes_per_sec);
        self.speed_limiters.insert(key, limiter);
    }

    /// Set bandwidth quota for a key (in bytes)
    pub fn set_bandwidth_limit(&self, key: String, max_bytes: i64) {
        let tracker = Arc::new(BandwidthTracker::new(max_bytes));
        self.bandwidth_trackers.insert(key, tracker);
    }

    /// Try to acquire a thread slot
    /// Returns Some(guard) if limit exists and acquired, or None if limit exceeded
    /// Returns Some(empty guard) if no limit is set (unlimited)
    pub fn try_acquire_thread(&self, key: &str) -> Option<ThreadGuard> {
        if let Some(limiter) = self.thread_limiters.get(key) {
            if limiter.try_acquire() {
                Some(ThreadGuard {
                    limiter: Some(limiter.clone()),
                })
            } else {
                None // Limit exceeded
            }
        } else {
            // No limit set = unlimited
            Some(ThreadGuard {
                limiter: None,
            })
        }
    }

    /// Get speed limiter for a key
    pub fn get_speed_limiter(&self, key: &str) -> Option<SpeedLimiter> {
        self.speed_limiters.get(key).map(|r| r.value().clone())
    }

    /// Add bytes to bandwidth tracker
    pub fn add_bandwidth(&self, key: &str, bytes: i64) -> Option<i64> {
        self.bandwidth_trackers.get(key).map(|r| r.add_bytes(bytes))
    }

    /// Check if bandwidth is exhausted
    pub fn is_bandwidth_exhausted(&self, key: &str) -> bool {
        self.bandwidth_trackers
            .get(key)
            .map(|r| r.is_exhausted())
            .unwrap_or(false)
    }

    /// Get current thread count
    pub fn get_thread_count(&self, key: &str) -> Option<i32> {
        self.thread_limiters.get(key).map(|r| r.current())
    }

    /// Get bandwidth usage
    pub fn get_bandwidth_usage(&self, key: &str) -> Option<(i64, i64)> {
        self.bandwidth_trackers.get(key).map(|r| (r.used(), r.remaining()))
    }

    /// Remove all limits for a key
    pub fn remove_key(&self, key: &str) {
        self.thread_limiters.remove(key);
        self.speed_limiters.remove(key);
        self.bandwidth_trackers.remove(key);
    }
}

/// RAII guard for thread limits
pub struct ThreadGuard {
    limiter: Option<Arc<ThreadLimiter>>,
}

impl Drop for ThreadGuard {
    fn drop(&mut self) {
        if let Some(ref limiter) = self.limiter {
            limiter.release();
        }
    }
}

impl Default for LimitsManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_thread_limiter() {
        let limiter = ThreadLimiter::new(2);
        assert!(limiter.try_acquire());
        assert!(limiter.try_acquire());
        assert!(!limiter.try_acquire());
        limiter.release();
        assert!(limiter.try_acquire());
    }

    #[test]
    fn test_bandwidth_tracker() {
        let tracker = BandwidthTracker::new(100);
        assert_eq!(tracker.add_bytes(50), 50);
        assert_eq!(tracker.add_bytes(30), 20);
        assert!(!tracker.is_exhausted());
        tracker.add_bytes(20);
        assert!(tracker.is_exhausted());
    }
}

