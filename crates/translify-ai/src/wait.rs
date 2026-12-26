//! Waiting: the clock, replaced in tests so that hours pass at once, what `Retry-After` asks
//! for, and the pause of a request until a rate limit resets.

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::time::{Duration, Instant, SystemTime};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::chat::RetryPolicy;

/// The time, and how to let it pass.
pub trait Clock: Send + Sync {
    /// The time of day.
    fn now(&self) -> SystemTime;
    /// The time since a fixed moment: never goes back, but may stop while the computer sleeps.
    fn elapsed(&self) -> Duration;
    /// Blocks the thread for `duration`.
    fn sleep(&self, duration: Duration);
}

/// The computer's clock.
#[derive(Debug)]
pub(crate) struct SystemClock(Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// What to do when the provider answers that a rate limit or a quota is reached (HTTP 429).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimits {
    /// Wait until the limit resets, however long it takes, up to `max_wait`. Otherwise only the
    /// short waits of the [`RetryPolicy`] are made.
    pub wait: bool,
    /// The longest a request waits, all its waits included.
    pub max_wait: Duration,
    /// The attempts made when the provider does not say when the limit resets.
    pub blind: RetryPolicy,
}

impl RateLimits {
    /// Waits up to `max_wait` for each request.
    pub fn waiting_up_to(max_wait: Duration) -> Self {
        Self { wait: true, max_wait, ..Self::default() }
    }
}

impl Default for RateLimits {
    fn default() -> Self {
        // Eight attempts in some twenty minutes: enough for the limits per minute.
        let blind = RetryPolicy { retries: 8, base_delay: Duration::from_secs(5), max_delay: Duration::from_secs(900) };
        Self { wait: false, max_wait: Duration::ZERO, blind }
    }
}

/// A request waiting for a rate limit to reset, told at the start, then about every second, and
/// once more with no time left when the request is made again. Displayed on one line, without
/// the API key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pause {
    /// The provider's answer.
    pub reason: String,
    /// The time left before the next attempt.
    pub left: Duration,
    /// When the next attempt is made.
    pub until: SystemTime,
    /// The translations done, and all those of the run, when known.
    pub progress: Option<(usize, usize)>,
}

impl Pause {
    /// The display without the reason, short enough to be rewritten on a line of a terminal.
    pub fn status(&self) -> String {
        let mut text = if self.left.is_zero() {
            "trying again now".to_owned()
        } else {
            format!("trying again at {}, in {}", moment(self.until, self.left), span(self.left))
        };
        if let Some((done, total)) = self.progress {
            text.push_str(&format!(" ({done} of {total} done, {} left)", total.saturating_sub(done)));
        }
        text
    }
}

impl fmt::Display for Pause {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.reason, self.status())
    }
}

/// The wait a `Retry-After` header asks for: seconds, or a date compared with the server's own
/// `date`, so that a wrong clock here changes nothing, or else with `now`.
pub(crate) fn retry_after(value: &str, date: Option<&str>, now: SystemTime) -> Option<Duration> {
    // A limit on absurd values, which would overflow a date. It is above any `max_wait`.
    const LONGEST: f64 = 100.0 * 365.0 * 86_400.0;
    let value = value.trim();
    if let Ok(seconds) = value.parse::<f64>() {
        return (seconds.is_finite() && seconds >= 0.0).then(|| Duration::from_secs_f64(seconds.ceil().min(LONGEST)));
    }
    let until = httpdate::parse_http_date(value).ok()?;
    let from = date.and_then(|date| httpdate::parse_http_date(date.trim()).ok()).unwrap_or(now);
    Some(until.duration_since(from).unwrap_or_default().min(Duration::from_secs_f64(LONGEST)))
}

/// `delay` and up to half as much, at random, so that clients limited together do not all come
/// back together.
pub(crate) fn jitter(delay: Duration) -> Duration {
    // A new `RandomState` hashes nothing to a random number: enough here without a dependency.
    let random = RandomState::new().build_hasher().finish() as f64 / u64::MAX as f64;
    delay + delay.mul_f64(random / 2.0)
}

/// A wait as `4 h 59 min`, `12 min` or `45 s`, rounded up.
pub(crate) fn span(duration: Duration) -> String {
    let seconds = duration.as_secs() + u64::from(duration.subsec_nanos() > 0);
    match (seconds, seconds.div_ceil(60)) {
        (0..60, _) => format!("{seconds} s"),
        (_, minutes @ 0..60) => format!("{minutes} min"),
        (_, minutes) if minutes % 60 == 0 => format!("{} h", minutes / 60),
        (_, minutes) => format!("{} h {} min", minutes / 60, minutes % 60),
    }
}

/// The local time `at`, reached after `left`: `18:04`, with its date when that is another day.
pub(crate) fn moment(at: SystemTime, left: Duration) -> String {
    moment_in(&TimeZone::system(), at, left)
}

fn moment_in(zone: &TimeZone, at: SystemTime, left: Duration) -> String {
    let local = |time: SystemTime| Timestamp::try_from(time).map(|time| time.to_zoned(zone.clone()));
    let (Ok(at), Ok(now)) = (local(at), local(at.checked_sub(left).unwrap_or(at))) else { return "an unknown time".to_owned() };
    at.strftime(if at.date() == now.date() { "%H:%M" } else { "%H:%M on %Y-%m-%d" }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn reads_every_format_of_retry_after() {
        let now = httpdate::parse_http_date("Sat, 26 Dec 2026 10:00:00 GMT").unwrap();
        let read = |value| retry_after(value, None, now);
        assert_eq!(read(" 18000 "), Some(seconds(18_000)));
        assert_eq!(read("0"), Some(Duration::ZERO));
        assert_eq!(read("1.2"), Some(seconds(2)), "rounded up, never early");
        assert_eq!(read("Sat, 26 Dec 2026 15:00:00 GMT"), Some(seconds(18_000)));
        assert_eq!(read("Saturday, 26-Dec-26 15:00:00 GMT"), Some(seconds(18_000)), "obsolete, still valid");
        assert_eq!(read("Sat Dec 26 15:00:00 2026"), Some(seconds(18_000)), "obsolete, still valid");
        assert_eq!(read("Sat, 26 Dec 2026 09:00:00 GMT"), Some(Duration::ZERO), "already past");
        for unusable in ["", "soon", "-5", "NaN", "inf", "2026-12-26"] {
            assert_eq!(read(unusable), None, "{unusable:?}");
        }
        assert!(read("99999999999999999999999").is_some_and(|wait| now.checked_add(wait).is_some()));
    }

    #[test]
    fn compares_a_date_with_the_server_clock() {
        // This computer is an hour late: counting from its clock would wait too long.
        let now = httpdate::parse_http_date("Sat, 26 Dec 2026 09:00:00 GMT").unwrap();
        let wait = retry_after("Sat, 26 Dec 2026 10:05:00 GMT", Some("Sat, 26 Dec 2026 10:00:00 GMT"), now);
        assert_eq!(wait, Some(seconds(300)));
    }

    #[test]
    fn jitter_only_adds_time() {
        for _ in 0..100 {
            let delay = jitter(seconds(10));
            assert!((seconds(10)..=seconds(15)).contains(&delay), "{delay:?}");
        }
    }

    #[test]
    fn tells_the_time_left_and_the_time_of_the_next_attempt() {
        let texts = [0, 45, 60, 61, 3_599, 3_600, 17_941, 86_400].map(|left| span(seconds(left)));
        assert_eq!(texts, ["0 s", "45 s", "1 min", "2 min", "1 h", "1 h", "5 h", "24 h"]);
        assert_eq!(span(seconds(17_940)), "4 h 59 min");
        assert_eq!(span(Duration::from_millis(1_200)), "2 s");

        let paris = TimeZone::fixed(jiff::tz::offset(1));
        let at = httpdate::parse_http_date("Sat, 26 Dec 2026 17:04:00 GMT").unwrap();
        assert_eq!(moment_in(&paris, at, seconds(3_600)), "18:04");
        assert_eq!(moment_in(&paris, at + seconds(8 * 3_600), seconds(8 * 3_600)), "02:04 on 2026-12-27");

        let pause =
            Pause { reason: "openai answered HTTP 429: slow down".into(), left: seconds(17_940), until: at, progress: Some((126, 1_000)) };
        let text = pause.to_string();
        assert!(text.starts_with("openai answered HTTP 429: slow down: trying again at "), "{text}");
        assert!(text.ends_with(", in 4 h 59 min (126 of 1000 done, 874 left)"), "{text}");
        let over = Pause { left: Duration::ZERO, progress: None, ..pause };
        assert_eq!(over.status(), "trying again now");
    }
}
