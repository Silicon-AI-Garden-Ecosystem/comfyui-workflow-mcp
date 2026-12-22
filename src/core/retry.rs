//! Retries are bounded so a flaky network cannot stretch one run past its deadline:
//! backoff with jitter avoids synchronized retries, and every wait is capped by that deadline.

use std::future::Future;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_ATTEMPTS: usize = 4;
const INITIAL_BACKOFF_MS: u64 = 100;
const MAX_BACKOFF_MS: u64 = 2_000;

pub(super) async fn with_retry<T, E, F, Fut>(
    deadline: Instant,
    retryable: impl Fn(&E) -> bool,
    mut operation: F,
) -> Result<T, E>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    let mut attempt = 1usize;
    loop {
        match operation().await {
            Ok(value) => return Ok(value),
            Err(err) if retryable(&err) && attempt < MAX_ATTEMPTS => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(err);
                }
                let delay = retry_delay(attempt).min(remaining);
                tracing::debug!(
                    attempt,
                    delay_ms = delay.as_millis() as u64,
                    "transient failure, retrying"
                );
                tokio::time::sleep(delay).await;
                if Instant::now() >= deadline {
                    return Err(err);
                }
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

fn retry_delay(attempt: usize) -> Duration {
    let shift = attempt.saturating_sub(1).min(4) as u32;
    let base = INITIAL_BACKOFF_MS
        .saturating_mul(1u64 << shift)
        .min(MAX_BACKOFF_MS);
    let jitter_bound = (base / 2).max(1);
    let jitter = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::from(duration.subsec_nanos()) % jitter_bound)
        .unwrap_or(0);
    Duration::from_millis((base + jitter).min(MAX_BACKOFF_MS))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum TestError {
        Transient,
        Permanent,
    }

    fn retryable(err: &TestError) -> bool {
        matches!(err, TestError::Transient)
    }

    #[tokio::test]
    async fn transient_failure_is_retried_until_success() {
        let attempts = AtomicUsize::new(0);
        let result: Result<&'static str, TestError> =
            with_retry(Instant::now() + Duration::from_secs(5), retryable, || {
                let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                async move {
                    if attempt == 0 {
                        Err(TestError::Transient)
                    } else {
                        Ok("ok")
                    }
                }
            })
            .await;

        assert_eq!(result.unwrap(), "ok");
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn permanent_failure_is_not_retried() {
        let attempts = AtomicUsize::new(0);
        let result: Result<(), TestError> =
            with_retry(Instant::now() + Duration::from_secs(5), retryable, || {
                attempts.fetch_add(1, Ordering::SeqCst);
                async { Err(TestError::Permanent) }
            })
            .await;

        assert_eq!(result.unwrap_err(), TestError::Permanent);
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn retry_stops_at_the_deadline() {
        let attempts = AtomicUsize::new(0);
        let result: Result<(), TestError> = with_retry(Instant::now(), retryable, || {
            attempts.fetch_add(1, Ordering::SeqCst);
            async { Err(TestError::Transient) }
        })
        .await;

        assert_eq!(result.unwrap_err(), TestError::Transient);
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
    }
}
