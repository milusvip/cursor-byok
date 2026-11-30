//! Defines retry policy for one logical model call.

use std::time::Duration;

use super::ModelCycleFailure;

pub(super) const MAX_MODEL_RETRIES: u32 = 8;
pub(super) const MODEL_RETRY_DELAY: Duration = Duration::from_secs(5);

pub(super) fn should_retry(failure: &ModelCycleFailure, retries: u32) -> bool {
    failure.retryable && retries < MAX_MODEL_RETRIES
}

/// Backoff for one retry attempt.
///
/// Relays that downgrade a tool call into prose do it intermittently, so the
/// same request usually succeeds on the next try. The first attempts therefore
/// go out almost immediately; a relay that is genuinely unreachable still ramps
/// up to the steady delay instead of being hammered.
pub(super) fn retry_delay(retries: u32) -> Duration {
    match retries {
        0 | 1 => Duration::from_millis(700),
        2 => Duration::from_millis(1_500),
        3 => Duration::from_secs(3),
        _ => MODEL_RETRY_DELAY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{ModelCycleFailure, RunFailure};

    fn failure(retryable: bool) -> ModelCycleFailure {
        ModelCycleFailure {
            failure: RunFailure::Provider("failed".into()),
            partial_text: String::new(),
            partial_reasoning: String::new(),
            usage: None,
            retryable,
        }
    }

    #[test]
    fn permits_eight_retries_after_the_initial_attempt() {
        let retryable = failure(true);
        for retries in 0..MAX_MODEL_RETRIES {
            assert!(should_retry(&retryable, retries));
        }
        assert!(!should_retry(&retryable, MAX_MODEL_RETRIES));
    }

    #[test]
    fn terminal_failures_never_retry() {
        assert!(!should_retry(&failure(false), 0));
    }

    #[test]
    fn first_retries_are_fast_and_later_ones_back_off() {
        assert_eq!(retry_delay(1), Duration::from_millis(700));
        assert_eq!(retry_delay(2), Duration::from_millis(1_500));
        assert_eq!(retry_delay(3), Duration::from_secs(3));
        assert_eq!(retry_delay(4), MODEL_RETRY_DELAY);
        assert_eq!(retry_delay(MAX_MODEL_RETRIES), MODEL_RETRY_DELAY);
        // Total wait must stay well under a minute so a leaky relay cannot
        // stall a Run for long.
        let total: Duration = (1..=MAX_MODEL_RETRIES).map(retry_delay).sum();
        assert!(
            total < Duration::from_secs(40),
            "total backoff was {total:?}"
        );
    }
}
