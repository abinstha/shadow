//! Bounded retry with a log line per failed attempt.

use std::fmt::Display;
use std::time::Duration;

/// Attempts per RPC operation (first try included).
pub const ATTEMPTS: u32 = 3;
/// Wait before retry n is `BASE_DELAY * n` (2 s, then 4 s).
pub const BASE_DELAY: Duration = Duration::from_secs(2);

/// Runs `op` up to `attempts` times. Logs every failure at WARN with the label and
/// the attempt number. Returns the last error after the final attempt.
pub fn with_retry<T, E: Display>(
    label: &str,
    attempts: u32,
    base_delay: Duration,
    sleep: impl Fn(Duration),
    mut op: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    let attempts = attempts.max(1);
    let mut n = 1;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if n < attempts => {
                let wait = base_delay.saturating_mul(n);
                tracing::warn!("{label}: attempt {n}/{attempts} failed: {e}; retrying in {}s", wait.as_secs());
                sleep(wait);
                n += 1;
            }
            Err(e) => {
                tracing::error!("{label}: attempt {n}/{attempts} failed: {e}; giving up");
                return Err(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn succeeds_after_transient_failures() {
        let calls = RefCell::new(0u32);
        let slept = RefCell::new(Vec::new());
        let r: Result<u32, String> = with_retry(
            "t",
            3,
            Duration::from_secs(2),
            |d| slept.borrow_mut().push(d),
            || {
                *calls.borrow_mut() += 1;
                if *calls.borrow() < 3 { Err("boom".into()) } else { Ok(42) }
            },
        );
        assert_eq!(r, Ok(42));
        assert_eq!(*calls.borrow(), 3);
        assert_eq!(*slept.borrow(), vec![Duration::from_secs(2), Duration::from_secs(4)]);
    }

    #[test]
    fn gives_up_after_the_bound_with_the_last_error() {
        let calls = RefCell::new(0u32);
        let r: Result<(), String> = with_retry("t", 3, Duration::ZERO, |_| {}, || {
            *calls.borrow_mut() += 1;
            Err(format!("fail {}", calls.borrow()))
        });
        assert_eq!(r, Err("fail 3".into()));
        assert_eq!(*calls.borrow(), 3);
    }

    #[test]
    fn first_success_does_not_sleep() {
        let slept = RefCell::new(0);
        let r: Result<u8, String> = with_retry("t", 3, Duration::from_secs(9), |_| *slept.borrow_mut() += 1, || Ok(1));
        assert_eq!(r, Ok(1));
        assert_eq!(*slept.borrow(), 0);
    }

    #[test]
    fn zero_attempts_still_tries_once() {
        let calls = RefCell::new(0u32);
        let r: Result<(), String> = with_retry("t", 0, Duration::ZERO, |_| {}, || {
            *calls.borrow_mut() += 1;
            Err("x".into())
        });
        assert_eq!(r, Err("x".into()));
        assert_eq!(*calls.borrow(), 1);
    }
}
