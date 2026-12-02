//! Learns GGG's rate limits from every response; nothing hardcoded.
//! One `RateGate` per policy (trade search and fetch are different policies).
//! The core picks no HTTP client: the caller passes header lookups.
//!
//! Headers: `X-Rate-Limit-Rules: Ip,Account`, `X-Rate-Limit-Ip: 5:10:60,15:60:300`
//! (max hits : period s : penalty s), `X-Rate-Limit-Ip-State: 1:10:0,1:60:0`
//! (hits : period s : seconds still restricted), `Retry-After: <s>`.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub max_hits: u32,
    pub period: Duration,
}

#[derive(Debug, Default)]
pub struct RateGate {
    limits: Vec<Limit>,
    /// Our own requests, oldest first, plus padding when the server counted more than we did.
    sent: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

impl RateGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn limits(&self) -> &[Limit] {
        &self.limits
    }

    /// How long to wait before the next request is safe. Zero = go.
    pub fn wait(&self, now: Instant) -> Duration {
        let mut wait = self.blocked_until.map_or(Duration::ZERO, |t| t.saturating_duration_since(now));
        for l in &self.limits {
            let in_window: Vec<Instant> = self.sent.iter().copied().filter(|&t| now.saturating_duration_since(t) < l.period).collect();
            if in_window.len() >= l.max_hits as usize {
                let frees_at = in_window[in_window.len() - l.max_hits as usize] + l.period;
                wait = wait.max(frees_at.saturating_duration_since(now));
            }
        }
        wait
    }

    /// Call right before sending a request on this policy.
    pub fn record_request(&mut self, now: Instant) {
        self.sent.push_back(now);
        let longest = self.limits.iter().map(|l| l.period).max().unwrap_or(Duration::ZERO);
        while self.sent.front().is_some_and(|&t| now.saturating_duration_since(t) >= longest.max(Duration::from_secs(1))) {
            self.sent.pop_front();
        }
    }

    /// Call with every response of this policy. `header` looks a header up by name (case-insensitive is the caller's job).
    pub fn update<H: Fn(&str) -> Option<String>>(&mut self, header: H, now: Instant) {
        if let Some(rules) = header("X-Rate-Limit-Rules") {
            self.limits.clear();
            for rule in rules.split(',').map(str::trim).filter(|r| !r.is_empty()) {
                let limits = header(&format!("X-Rate-Limit-{rule}")).unwrap_or_default();
                let state = header(&format!("X-Rate-Limit-{rule}-State")).unwrap_or_default();
                let states: Vec<[u64; 3]> = state.split(',').filter_map(triple).collect();
                for (i, [max_hits, period, _penalty]) in limits.split(',').filter_map(triple).enumerate() {
                    if max_hits == 0 || period == 0 {
                        continue;
                    }
                    let limit = Limit { max_hits: max_hits as u32, period: Duration::from_secs(period) };
                    self.limits.push(limit);
                    if let Some(&[hits, _, restricted]) = states.get(i) {
                        if restricted > 0 {
                            self.block(now + Duration::from_secs(restricted));
                        }
                        // the server saw more hits than we know of (restart, other app): count them as just sent
                        let known = self.sent.iter().filter(|&&t| now.saturating_duration_since(t) < limit.period).count() as u64;
                        (known..hits).for_each(|_| self.sent.push_back(now));
                    }
                }
            }
        }
        if let Some(secs) = header("Retry-After").and_then(|v| v.trim().parse::<u64>().ok()) {
            self.block(now + Duration::from_secs(secs));
        }
    }

    fn block(&mut self, until: Instant) {
        self.blocked_until = Some(self.blocked_until.map_or(until, |b| b.max(until)));
    }
}

fn triple(s: &str) -> Option<[u64; 3]> {
    let mut it = s.trim().split(':').map(|n| n.parse::<u64>().ok());
    let t = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers<'a>(h: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| h.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string())
    }

    #[test]
    fn learns_limits_and_waits() {
        let now = Instant::now();
        let mut g = RateGate::new();
        g.update(headers(&[("X-Rate-Limit-Rules", "Ip"), ("X-Rate-Limit-Ip", "2:10:60,5:60:300"), ("X-Rate-Limit-Ip-State", "0:10:0,0:60:0")]), now);
        assert_eq!(g.limits(), [Limit { max_hits: 2, period: Duration::from_secs(10) }, Limit { max_hits: 5, period: Duration::from_secs(60) }]);
        assert_eq!(g.wait(now), Duration::ZERO);
        g.record_request(now);
        g.record_request(now + Duration::from_secs(3));
        // 2 hits in 10 s: wait until the first leaves the window
        assert_eq!(g.wait(now + Duration::from_secs(4)), Duration::from_secs(6));
        assert_eq!(g.wait(now + Duration::from_secs(10)), Duration::ZERO);
    }

    #[test]
    fn server_state_counts_hits_we_did_not_send() {
        let now = Instant::now();
        let mut g = RateGate::new();
        g.update(headers(&[("X-Rate-Limit-Rules", "Account"), ("X-Rate-Limit-Account", "3:5:60"), ("X-Rate-Limit-Account-State", "3:5:0")]), now);
        assert_eq!(g.wait(now), Duration::from_secs(5));
    }

    #[test]
    fn restriction_and_retry_after_block() {
        let now = Instant::now();
        let mut g = RateGate::new();
        g.update(headers(&[("X-Rate-Limit-Rules", "Ip"), ("X-Rate-Limit-Ip", "8:10:60"), ("X-Rate-Limit-Ip-State", "9:10:60")]), now);
        assert_eq!(g.wait(now), Duration::from_secs(60));
        g.update(headers(&[("Retry-After", "120")]), now);
        assert_eq!(g.wait(now), Duration::from_secs(120));
    }

    #[test]
    fn bad_headers_are_ignored() {
        let mut g = RateGate::new();
        g.update(headers(&[("X-Rate-Limit-Rules", "Ip"), ("X-Rate-Limit-Ip", "x:1:2,0:10:1,1:2")]), Instant::now());
        assert!(g.limits().is_empty());
    }
}
