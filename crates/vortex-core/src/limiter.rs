use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;

/// Async token-bucket speed limiter (`0` = unlimited).
pub struct SpeedLimiter {
    limit_bps: AtomicU64,
    bucket: Mutex<BucketState>,
}

struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

impl SpeedLimiter {
    pub fn new(limit_bps: u64) -> Self {
        Self {
            limit_bps: AtomicU64::new(limit_bps),
            bucket: Mutex::new(BucketState {
                tokens: limit_bps as f64,
                last_refill: Instant::now(),
            }),
        }
    }

    pub fn set_limit_bps(&self, limit_bps: u64) {
        self.limit_bps.store(limit_bps, Ordering::Relaxed);
    }

    pub fn limit_bps(&self) -> u64 {
        self.limit_bps.load(Ordering::Relaxed)
    }

    /// Waits until `bytes` tokens are available under the configured bandwidth cap.
    pub async fn acquire(&self, bytes: usize) {
        let mut remaining = bytes as f64;
        while remaining > 0.0 {
            let limit = self.limit_bps.load(Ordering::Relaxed);
            if limit == 0 {
                return;
            }
            let rate = limit as f64;
            let wait = {
                let mut b = self.bucket.lock().await;
                let now = Instant::now();
                let elapsed = now.duration_since(b.last_refill).as_secs_f64();
                b.last_refill = now;
                b.tokens = (b.tokens + elapsed * rate).min(rate);

                if b.tokens >= remaining {
                    b.tokens -= remaining;
                    return;
                }
                if b.tokens > 0.0 {
                    remaining -= b.tokens;
                    b.tokens = 0.0;
                }
                let needed_secs = (remaining / rate).clamp(0.005, 0.25);
                Duration::from_secs_f64(needed_secs)
            };
            tokio::time::sleep(wait).await;
        }
    }
}
