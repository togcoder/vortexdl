use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Tier-0 network resilience policy controlling recovery budgets, timeouts, and stall detection.
#[derive(Debug, Clone)]
pub struct ResiliencePolicy {
    /// Maximum total time to wait while offline (`None` = patient/infinite auto-resume).
    pub max_network_wait: Option<Duration>,
    /// Initial backoff delay after a network error.
    pub network_backoff_base: Duration,
    /// Ceiling for exponential network backoff.
    pub network_backoff_max: Duration,
    /// Maximum consecutive 5xx server failures without progress before failing.
    pub max_server_retries: u32,
    /// Per-read timeout for stream chunks.
    pub read_timeout: Duration,
    /// Connection timeout for TCP/TLS handshake.
    pub connect_timeout: Duration,
    /// Minimum bytes/sec over `stall_window` before treating a trickle connection as stalled (`0` disables).
    pub min_speed_bps: u64,
    /// Evaluation window for low-speed stall detection.
    pub stall_window: Duration,
    /// Minimum remaining segment size required before another worker steals its tail.
    pub min_split_half_bytes: u64,
    /// How often progress snapshots are emitted.
    pub progress_interval: Duration,
    /// How often `.vortex.json` checkpoint is flushed atomically during active transfer.
    pub checkpoint_interval: Duration,
}

impl Default for ResiliencePolicy {
    fn default() -> Self {
        Self {
            // Unlike SwiftDL's 39.5s hard cliff, VortexDL waits patiently across Wi-Fi drops,
            // router reboots, VPN switches, or overnight outages until connectivity returns.
            max_network_wait: None,
            network_backoff_base: Duration::from_secs(1),
            network_backoff_max: Duration::from_secs(15),
            max_server_retries: 16,
            read_timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(15),
            min_speed_bps: 4 * 1024,
            stall_window: Duration::from_secs(10),
            min_split_half_bytes: 512 * 1024,
            progress_interval: Duration::from_millis(250),
            checkpoint_interval: Duration::from_secs(1),
        }
    }
}

impl ResiliencePolicy {
    /// Fast timings suitable for automated integration tests without compromising state-machine logic.
    pub fn fast_for_tests() -> Self {
        Self {
            max_network_wait: Some(Duration::from_secs(15)),
            network_backoff_base: Duration::from_millis(40),
            network_backoff_max: Duration::from_millis(120),
            max_server_retries: 8,
            read_timeout: Duration::from_secs(3),
            connect_timeout: Duration::from_secs(3),
            min_speed_bps: 0,
            stall_window: Duration::from_secs(2),
            min_split_half_bytes: 16 * 1024,
            progress_interval: Duration::from_millis(50),
            checkpoint_interval: Duration::from_millis(150),
        }
    }

    /// Computes capped exponential backoff with +-20% jitter so workers don't stampede together.
    pub fn backoff_for_attempt(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(10);
        let base_ms = self.network_backoff_base.as_millis() as u64;
        let max_ms = self.network_backoff_max.as_millis() as u64;
        let raw_ms = base_ms.saturating_mul(1u64 << shift).min(max_ms).max(1);

        // Lightweight entropy from UUID v4 without pulling an extra PRNG crate.
        let sample = (uuid::Uuid::new_v4().as_u128() & 0xFFFF) as u64;
        // Map to [80%, 120%] of raw_ms.
        let factor_millis = 800 + (sample % 401);
        let jittered = (raw_ms.saturating_mul(factor_millis) / 1000).max(1);
        Duration::from_millis(jittered)
    }
}

/// Coordinates target & live worker concurrency, scaling down on 429/503 and recovering smoothly.
#[derive(Debug)]
pub struct AdaptiveConcurrency {
    max_connections: usize,
    target_connections: AtomicUsize,
    active_workers: AtomicUsize,
    clean_chunks_since_limit: AtomicUsize,
}

impl AdaptiveConcurrency {
    pub fn new(initial: usize) -> Self {
        let clamped = initial.clamp(1, 64);
        Self {
            max_connections: clamped,
            target_connections: AtomicUsize::new(clamped),
            active_workers: AtomicUsize::new(clamped),
            clean_chunks_since_limit: AtomicUsize::new(0),
        }
    }

    pub fn target(&self) -> usize {
        self.target_connections.load(Ordering::Relaxed)
    }

    pub fn active_workers(&self) -> usize {
        self.active_workers.load(Ordering::Relaxed)
    }

    /// Halves target concurrency (minimum 1) when server signals 429/503 overload.
    pub fn on_rate_limit(&self) -> usize {
        self.clean_chunks_since_limit.store(0, Ordering::Relaxed);
        let mut cur = self.target_connections.load(Ordering::Acquire);
        loop {
            let next = (cur / 2).max(1);
            match self.target_connections.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return next,
                Err(actual) => cur = actual,
            }
        }
    }

    /// Gradually recovers target concurrency after sustained error-free progress.
    pub fn on_progress_chunk(&self) {
        let count = self.clean_chunks_since_limit.fetch_add(1, Ordering::Relaxed) + 1;
        if count >= 32 {
            self.clean_chunks_since_limit.store(0, Ordering::Relaxed);
            let mut cur = self.target_connections.load(Ordering::Acquire);
            while cur < self.max_connections {
                let next = (cur + 1).min(self.max_connections);
                match self.target_connections.compare_exchange_weak(
                    cur,
                    next,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(actual) => cur = actual,
                }
            }
        }
    }

    /// Atomically retires a redundant worker while guaranteeing at least 1 worker stays alive.
    pub fn try_retire(&self) -> bool {
        let target = self.target_connections.load(Ordering::Acquire);
        let mut active = self.active_workers.load(Ordering::Acquire);
        while active > target && active > 1 {
            match self.active_workers.compare_exchange_weak(
                active,
                active - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => active = actual,
            }
        }
        false
    }

    pub fn mark_worker_exited(&self) {
        let mut cur = self.active_workers.load(Ordering::Acquire);
        while cur > 0 {
            match self.active_workers.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_concurrency_scales_down_and_never_retires_last_worker() {
        let ac = AdaptiveConcurrency::new(8);
        assert_eq!(ac.target(), 8);
        assert_eq!(ac.on_rate_limit(), 4);
        assert_eq!(ac.on_rate_limit(), 2);
        assert_eq!(ac.on_rate_limit(), 1);
        assert_eq!(ac.on_rate_limit(), 1);

        let mut retired = 0;
        for _ in 0..8 {
            if ac.try_retire() {
                retired += 1;
            }
        }
        assert_eq!(retired, 7);
        assert_eq!(ac.active_workers(), 1);
    }
}
