//! Jittered exponential backoff and a consecutive-failure circuit.
//!
//! Transient ingest errors (transport, HTTP 408/425/429/5xx) are retried
//! with full jitter. Permanent backend errors (auth, not-found) fail
//! immediately. After [`CIRCUIT_THRESHOLD`] exhausted retry sequences the
//! circuit opens so concurrent workers stop piling onto a rate-limited
//! cluster.

use std::error::Error;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use qql_core::error::{QqlError, is_retryable, is_retryable_message};

use super::pacer::Pacer;

/// Attempts per call (first try + retries).
pub(crate) const MAX_ATTEMPTS: u32 = 6;
/// Exhausted retry sequences before the ingest circuit opens.
pub(crate) const CIRCUIT_THRESHOLD: u32 = 3;
const BASE_DELAY: Duration = Duration::from_millis(100);
const MAX_DELAY: Duration = Duration::from_secs(10);

/// Shareable across concurrent upsert workers.
#[derive(Debug)]
pub(crate) struct Circuit {
    consecutive_exhausted: AtomicU32,
    open: AtomicBool,
}

impl Default for Circuit {
    fn default() -> Self {
        Self {
            consecutive_exhausted: AtomicU32::new(0),
            open: AtomicBool::new(false),
        }
    }
}

impl Circuit {
    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    pub(crate) fn on_success(&self) {
        self.consecutive_exhausted.store(0, Ordering::Release);
        self.open.store(false, Ordering::Release);
    }

    pub(crate) fn record_exhausted(&self) {
        let n = self.consecutive_exhausted.fetch_add(1, Ordering::AcqRel) + 1;
        if n >= CIRCUIT_THRESHOLD {
            self.open.store(true, Ordering::Release);
        }
    }
}

/// Retryability for untyped errors: downcast to [`QqlError`] when possible,
/// else fall back to the shared message classifier.
fn is_retryable_error(err: &(dyn Error + 'static)) -> bool {
    if let Some(qql) = err.downcast_ref::<QqlError>() {
        return is_retryable(qql);
    }
    is_retryable_message(&err.to_string())
}

/// Full jitter on exponential backoff: `U(0, min(cap, base*2^attempt))`.
pub(crate) fn backoff(attempt: u32) -> Duration {
    let exp = BASE_DELAY.saturating_mul(1u32 << attempt.min(6));
    let cap = u64::try_from(exp.min(MAX_DELAY).as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(jitter(cap.saturating_add(1)))
}

/// Process-wide jitter sequence. Every draw advances it, so concurrent
/// workers that fail in the same instant still get distinct delays instead
/// of backing off in lockstep (raw `subsec_nanos` collides at coarse clocks).
static JITTER_STATE: AtomicU64 = AtomicU64::new(0);

fn jitter(cap: u64) -> u64 {
    const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;
    let seq = JITTER_STATE.fetch_add(GOLDEN, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    splitmix64(seq ^ nanos) % cap.max(1)
}

/// SplitMix64 finalizer: decorrelates nearby seeds.
fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Server-requested delay (`Retry-After`, seconds) when the typed error
/// carries one, capped at [`MAX_DELAY`].
fn retry_after(err: &(dyn Error + 'static)) -> Option<Duration> {
    let secs: u64 = err
        .downcast_ref::<QqlError>()?
        .field("retry_after")?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(secs).min(MAX_DELAY))
}

/// Retry `op` on transient errors. Non-retryable failures propagate
/// immediately. An open circuit fails fast without calling `op`.
///
/// `pacer` covers retry attempts only: the caller already acquired a token for
/// the first attempt.
pub(crate) async fn retry<T, F, Fut>(
    circuit: &Circuit,
    pacer: Option<&Pacer>,
    mut op: F,
) -> Result<T, Box<dyn Error>>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, Box<dyn Error>>>,
{
    if circuit.is_open() {
        return Err(
            "migrate circuit open: too many consecutive transient failures (HTTP 429/5xx or transport)"
                .into(),
        );
    }
    let mut last: Option<Box<dyn Error>> = None;
    for attempt in 0..MAX_ATTEMPTS {
        if attempt > 0
            && let Some(pacer) = pacer
        {
            pacer.acquire().await;
        }
        match op().await {
            Ok(value) => {
                circuit.on_success();
                return Ok(value);
            }
            Err(err) if is_retryable_error(err.as_ref()) => {
                let delay = retry_after(err.as_ref()).unwrap_or_else(|| backoff(attempt));
                last = Some(err);
                if attempt + 1 < MAX_ATTEMPTS {
                    tokio::time::sleep(delay).await;
                    if circuit.is_open() {
                        return Err(
                            "migrate circuit open: too many consecutive transient failures (HTTP 429/5xx or transport)"
                                .into(),
                        );
                    }
                }
            }
            Err(err) => return Err(err),
        }
    }
    circuit.record_exhausted();
    Err(last.unwrap_or_else(|| "migrate retry exhausted without an error".into()))
}

#[cfg(test)]
mod tests {
    use super::{CIRCUIT_THRESHOLD, Circuit};
    use qql_core::error::{QqlError, is_retryable};

    #[test]
    fn transport_and_429_are_retryable_auth_is_not() {
        let transport = QqlError::transport("QQL-TRANSPORT", "connection reset", None);
        assert!(is_retryable(&transport));
        let rate =
            QqlError::backend("QQL-BACKEND-HTTP", "too many requests", None).with_status(429);
        assert!(is_retryable(&rate));
        let auth = QqlError::backend("QQL-BACKEND-AUTH", "forbidden", None).with_status(403);
        assert!(!is_retryable(&auth));
        let missing = QqlError::backend(
            "QQL-BACKEND-COLLECTION-NOT-FOUND",
            "no such collection",
            None,
        )
        .with_status(404);
        assert!(!is_retryable(&missing));
    }

    #[test]
    fn circuit_opens_after_threshold_and_resets_on_success() {
        let circuit = Circuit::default();
        for _ in 0..CIRCUIT_THRESHOLD - 1 {
            circuit.record_exhausted();
            assert!(!circuit.is_open());
        }
        circuit.record_exhausted();
        assert!(circuit.is_open());
        circuit.on_success();
        assert!(!circuit.is_open());
    }

    #[test]
    fn concurrent_backoffs_do_not_move_in_lockstep() {
        let delays: std::collections::HashSet<_> = (0..32).map(|_| super::backoff(6)).collect();
        assert!(
            delays.len() > 8,
            "32 back-to-back draws must spread out, got {} distinct",
            delays.len()
        );
    }

    #[test]
    fn retry_after_field_overrides_backoff() {
        let err: Box<dyn std::error::Error> =
            QqlError::backend("QQL-BACKEND-HTTP", "slow down", None)
                .with_status(429)
                .with_field("retry_after", "3")
                .into();
        assert_eq!(
            super::retry_after(err.as_ref()),
            Some(std::time::Duration::from_secs(3))
        );
        let plain: Box<dyn std::error::Error> = "boom".into();
        assert_eq!(super::retry_after(plain.as_ref()), None);
    }

    #[test]
    fn backoff_stays_within_cap() {
        assert!(super::backoff(0) <= std::time::Duration::from_millis(100));
        for attempt in 0..8 {
            assert!(
                super::backoff(attempt) <= std::time::Duration::from_secs(10),
                "attempt {attempt} exceeds the 10s cap"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn retry_consumes_a_pacer_token_per_attempt() {
        use std::sync::atomic::{AtomicU32, Ordering};

        let pacer = super::Pacer::new(1).expect("1 rps pacing");
        // `upsert_one` already took the first-attempt token; retry paces retries.
        pacer.acquire().await;
        let circuit = Circuit::default();
        let attempts = AtomicU32::new(0);
        let start = tokio::time::Instant::now();
        super::retry(&circuit, Some(&pacer), || async {
            if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(QqlError::transport("QQL-TRANSPORT", "connection reset", None).into())
            } else {
                Ok(())
            }
        })
        .await
        .expect("second attempt succeeds");
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert!(
            start.elapsed() >= std::time::Duration::from_secs(1),
            "one retry at 1 rps must wait a full slot: {:?}",
            start.elapsed()
        );
    }
}
