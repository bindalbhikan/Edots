//! One way to try a call again (Python: `ultron/core/retry.py`).
//!
//! `retry(&policy, what, |e| worth_another_try(e), || call())`: the call is tried up to the policy's number of
//! times while the error is one worth another try; every failed try is logged as a warning, and after the last one
//! the error itself is returned. Which errors are worth another try is the caller's choice; for HTTP that choice is
//! made once, in [`crate::http`], so a request that changes something is never sent twice by mistake.

use std::time::Duration;

/// How often and how long to wait: `tries` in all; `wait(n)` before try n + 1 (n counts from 1).
#[derive(Clone)]
pub struct Policy {
    pub tries: u32,
    pub wait: fn(u32, &Waits) -> Duration,
    pub waits: Waits,
}

/// The numbers behind a wait: a doubling backoff from `first` up to `cap` seconds, or a fixed list.
#[derive(Clone, Debug)]
pub enum Waits {
    Backoff { first: f64, cap: f64 },
    Fixed(Vec<f64>),
}

impl Policy {
    /// first, 2 x first, 4 x first ... seconds, at most cap (Python `backoff(first, cap)`).
    pub fn backoff(tries: u32, first: f64, cap: f64) -> Self {
        Self {
            tries,
            wait: wait_of,
            waits: Waits::Backoff { first, cap },
        }
    }

    /// The given seconds after each try (Python Drive's `RETRY_PAUSES`); the last entry is used past the end.
    pub fn fixed(tries: u32, pauses: &[f64]) -> Self {
        Self {
            tries,
            wait: wait_of,
            waits: Waits::Fixed(pauses.to_vec()),
        }
    }

    pub fn delay(&self, attempt: u32) -> Duration {
        (self.wait)(attempt, &self.waits)
    }
}

fn wait_of(attempt: u32, waits: &Waits) -> Duration {
    let secs = match waits {
        Waits::Backoff { first, cap } => (first * 2f64.powi(attempt.saturating_sub(1) as i32)).min(*cap),
        Waits::Fixed(list) => {
            let i = (attempt.saturating_sub(1) as usize).min(list.len().saturating_sub(1));
            list.get(i).copied().unwrap_or(0.0)
        }
    };
    Duration::from_secs_f64(secs.max(0.0))
}

/// Calls `call` until it succeeds, the error is not worth another try, or the tries run out. `tries_for` may
/// lower the number of tries for a kind of error (Python's callable `tries`); `sleep` is injectable for tests.
pub fn retry_with<T, E: std::fmt::Display>(
    policy: &Policy,
    what: &str,
    worth_another_try: impl Fn(&E) -> bool,
    tries_for: impl Fn(&E) -> u32,
    sleep: impl Fn(Duration),
    mut call: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match call() {
            Ok(v) => return Ok(v),
            Err(e) => {
                if !worth_another_try(&e) {
                    return Err(e);
                }
                eprintln!("WARNING {what} failed: {e} (attempt {attempt})");
                if attempt >= tries_for(&e).min(policy.tries) {
                    return Err(e);
                }
                sleep(policy.delay(attempt));
            }
        }
    }
}

/// [`retry_with`] with the policy's tries for every error and a real sleep.
pub fn retry<T, E: std::fmt::Display>(
    policy: &Policy,
    what: &str,
    worth_another_try: impl Fn(&E) -> bool,
    call: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    retry_with(
        policy,
        what,
        worth_another_try,
        |_| policy.tries,
        std::thread::sleep,
        call,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let p = Policy::backoff(7, 3.0, 60.0);
        let secs: Vec<u64> = (1..=7).map(|n| p.delay(n).as_secs()).collect();
        assert_eq!(secs, [3, 6, 12, 24, 48, 60, 60]);
    }

    #[test]
    fn fixed_pauses_keep_the_last() {
        let p = Policy::fixed(3, &[10.0, 30.0, 0.0]);
        assert_eq!(
            [p.delay(1).as_secs(), p.delay(2).as_secs(), p.delay(5).as_secs()],
            [10, 30, 0]
        );
    }

    #[test]
    fn stops_at_the_tries_and_on_a_final_error() {
        let calls = Cell::new(0);
        let p = Policy::backoff(4, 0.0, 0.0);
        let r: Result<(), String> = retry_with(
            &p,
            "x",
            |_| true,
            |_| 4,
            |_| {},
            || {
                calls.set(calls.get() + 1);
                Err("boom".into())
            },
        );
        assert!(r.is_err());
        assert_eq!(calls.get(), 4);

        calls.set(0);
        let r: Result<(), String> = retry_with(
            &p,
            "x",
            |e: &String| e != "final",
            |_| 4,
            |_| {},
            || {
                calls.set(calls.get() + 1);
                Err("final".into())
            },
        );
        assert!(r.is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn fewer_tries_for_some_errors() {
        let calls = Cell::new(0);
        let p = Policy::backoff(7, 0.0, 0.0);
        let r: Result<(), String> = retry_with(
            &p,
            "x",
            |_| true,
            |e: &String| if e == "404" { 3 } else { 7 },
            |_| {},
            || {
                calls.set(calls.get() + 1);
                Err("404".into())
            },
        );
        assert!(r.is_err());
        assert_eq!(calls.get(), 3);
    }
}
