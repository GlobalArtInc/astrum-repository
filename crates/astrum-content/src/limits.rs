use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use astrum_blob::ContentStream;
use astrum_db::system::DownloadLimits;
use astrum_security::sessions::throttle_address;
use futures_util::{StreamExt, stream};
use tokio::time::Instant as AsyncInstant;

pub const RATE_MESSAGE: &str = "too many download requests";
pub const CONCURRENT_MESSAGE: &str = "too many concurrent downloads";

const PRUNE_ABOVE: usize = 50_000;
const IDLE: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, Default)]
pub struct Limits {
    inner: Arc<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    requests: Mutex<HashMap<String, Bucket>>,
    active: AtomicUsize,
    bandwidth: Mutex<Bandwidth>,
}

#[derive(Debug)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

#[derive(Debug)]
struct Bandwidth {
    tokens: f64,
    at: AsyncInstant,
    rate: f64,
}

impl Default for Bandwidth {
    fn default() -> Self {
        Self {
            tokens: 0.0,
            at: AsyncInstant::now(),
            rate: 0.0,
        }
    }
}

#[derive(Debug)]
pub struct DownloadGuard {
    inner: Arc<Inner>,
}

impl Drop for DownloadGuard {
    fn drop(&mut self) {
        self.inner.active.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Limits {
    pub fn check_request(&self, client: &str, limits: &DownloadLimits) -> Result<(), Duration> {
        if !limits.enabled || limits.requests_per_second == 0 {
            return Ok(());
        }
        let burst = if limits.burst == 0 {
            limits.requests_per_second
        } else {
            limits.burst
        }
        .max(1) as f64;
        let rate = f64::from(limits.requests_per_second);
        let key = throttle_address(client.parse::<IpAddr>().ok());
        let now = Instant::now();
        let mut buckets = self
            .inner
            .requests
            .lock()
            .expect("the download rate limit lock is never poisoned");
        if buckets.len() > PRUNE_ABOVE {
            buckets.retain(|_, bucket| now.duration_since(bucket.at) < IDLE);
        }
        let bucket = buckets.entry(key).or_insert(Bucket {
            tokens: burst,
            at: now,
        });
        let available =
            (bucket.tokens + now.duration_since(bucket.at).as_secs_f64() * rate).min(burst);
        if available >= 1.0 {
            *bucket = Bucket {
                tokens: available - 1.0,
                at: now,
            };
            return Ok(());
        }
        *bucket = Bucket {
            tokens: available,
            at: now,
        };
        Err(Duration::from_secs_f64((1.0 - available) / rate))
    }

    pub fn begin(&self, max_concurrent: u32) -> Option<DownloadGuard> {
        let limit = max_concurrent as usize;
        loop {
            let active = self.inner.active.load(Ordering::Acquire);
            if limit > 0 && active >= limit {
                return None;
            }
            if self
                .inner
                .active
                .compare_exchange_weak(active, active + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Some(DownloadGuard {
                    inner: Arc::clone(&self.inner),
                });
            }
        }
    }

    pub async fn pace(&self, bytes_per_second: u32, bytes: usize) {
        if bytes_per_second == 0 || bytes == 0 {
            return;
        }
        let wait = {
            let mut bucket = self
                .inner
                .bandwidth
                .lock()
                .expect("the download bandwidth lock is never poisoned");
            let now = AsyncInstant::now();
            let rate = f64::from(bytes_per_second);
            if bucket.rate != rate {
                bucket.rate = rate;
                bucket.tokens = 0.0;
                bucket.at = now;
            } else {
                let elapsed = now.duration_since(bucket.at).as_secs_f64();
                bucket.tokens = (bucket.tokens + elapsed * rate).min(rate);
                bucket.at = now;
            }
            bucket.tokens -= bytes as f64;
            match bucket.tokens < 0.0 {
                true => Duration::from_secs_f64(-bucket.tokens / rate),
                false => Duration::ZERO,
            }
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    pub fn stream(
        &self,
        stream: ContentStream,
        bytes_per_second: u32,
        guard: DownloadGuard,
    ) -> ContentStream {
        let limits = self.clone();
        stream::unfold(
            (stream, guard, limits, bytes_per_second),
            |(mut stream, guard, limits, bytes_per_second)| async move {
                match stream.next().await {
                    Some(Ok(chunk)) => {
                        limits.pace(bytes_per_second, chunk.len()).await;
                        Some((Ok(chunk), (stream, guard, limits, bytes_per_second)))
                    }
                    Some(Err(error)) => {
                        Some((Err(error), (stream, guard, limits, bytes_per_second)))
                    }
                    None => {
                        drop(guard);
                        None
                    }
                }
            },
        )
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;

    fn settings(
        requests_per_second: u32,
        burst: u32,
        max_concurrent: u32,
        bytes_per_second: u32,
    ) -> DownloadLimits {
        DownloadLimits {
            requests_per_second,
            burst,
            max_concurrent,
            bytes_per_second,
            enabled: true,
            notes: String::new(),
        }
    }

    #[test]
    fn a_bucket_lets_a_burst_through_and_then_waits() {
        let limits = Limits::default();
        let settings = settings(1000, 2, 0, 0);
        assert!(limits.check_request("198.51.100.1", &settings).is_ok());
        assert!(limits.check_request("198.51.100.1", &settings).is_ok());
        let wait = limits.check_request("198.51.100.1", &settings).unwrap_err();
        assert!(
            wait > Duration::ZERO && wait <= Duration::from_millis(10),
            "{wait:?}"
        );
        assert!(limits.check_request("198.51.100.2", &settings).is_ok());
        std::thread::sleep(Duration::from_millis(5));
        assert!(limits.check_request("198.51.100.1", &settings).is_ok());
    }

    #[test]
    fn an_empty_burst_uses_one_second_of_requests() {
        let limits = Limits::default();
        let settings = settings(2, 0, 0, 0);
        assert!(limits.check_request("198.51.100.1", &settings).is_ok());
        assert!(limits.check_request("198.51.100.1", &settings).is_ok());
        assert!(limits.check_request("198.51.100.1", &settings).is_err());
    }

    #[test]
    fn spellings_and_ipv6_prefixes_share_a_bucket() {
        let limits = Limits::default();
        let settings = settings(1, 1, 0, 0);
        assert!(limits.check_request("2001:db8:1:2::1", &settings).is_ok());
        assert!(
            limits
                .check_request("2001:db8:1:2:ffff::9", &settings)
                .is_err()
        );
        assert!(limits.check_request("2001:db8:1:3::1", &settings).is_ok());
        assert!(limits.check_request("198.51.100.1", &settings).is_ok());
        assert!(
            limits
                .check_request("::ffff:198.51.100.1", &settings)
                .is_err()
        );
        assert!(limits.check_request("", &settings).is_ok());
        assert!(limits.check_request("not-an-address", &settings).is_err());
    }

    #[test]
    fn disabled_or_zero_rate_never_refuses() {
        let limits = Limits::default();
        for settings in [
            settings(0, 0, 0, 0),
            DownloadLimits {
                enabled: false,
                ..settings(1, 1, 0, 0)
            },
        ] {
            for _ in 0..10 {
                assert!(limits.check_request("198.51.100.1", &settings).is_ok());
            }
        }
    }

    #[test]
    fn concurrent_downloads_are_counted_until_their_guards_are_dropped() {
        let limits = Limits::default();
        let first = limits.begin(1).expect("the first download fits");
        assert!(limits.begin(1).is_none());
        drop(first);
        let second = limits.begin(1).expect("the slot was released");
        let third = limits.begin(1);
        assert!(third.is_none());
        drop(second);
        assert!(limits.begin(0).is_some());
        assert!(limits.begin(0).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn bandwidth_pacing_spends_one_budget_for_every_chunk() {
        let limits = Limits::default();
        let chunks = stream::iter([
            Ok::<Bytes, std::io::Error>(Bytes::from(vec![1; 1000])),
            Ok(Bytes::from(vec![2; 1000])),
            Ok(Bytes::from(vec![3; 1000])),
        ])
        .boxed();
        let guard = limits.begin(1).unwrap();
        let mut paced = limits.stream(chunks, 1000, guard);
        let started = tokio::time::Instant::now();
        let mut bytes = 0;
        while let Some(item) = paced.next().await {
            bytes += item.unwrap().len();
        }
        assert_eq!(bytes, 3000);
        assert_eq!(started.elapsed(), Duration::from_secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn clones_share_one_bandwidth_budget() {
        let limits = Limits::default();
        let other = limits.clone();
        let started = tokio::time::Instant::now();
        tokio::join!(limits.pace(1000, 1000), other.pace(1000, 1000));
        assert_eq!(started.elapsed(), Duration::from_secs(2));
    }
}
