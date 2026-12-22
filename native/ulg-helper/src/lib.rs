//! Native helper library for Urmate Local Gateway.
//! MIT (c) Gaurav Kumar Yadav, urmate.tech
//!
//! Scope rule: a helper binary exists only where a separate process
//! boundary is genuinely needed. The modes implemented here:
//!
//! - [`acp`] — ACP (Agent Client Protocol) host over stdio JSON-RPC,
//!   forwarding prompts to the loopback gateway.
//! - [`runner`] — sandboxed child-process runner (scrubbed env, timeout,
//!   capped output).
//! - [`remote`] — remote-workspace helper: jailed file access and
//!   allowlisted exec over TCP JSON-RPC, loopback by default.
//! - [`verify`] — end-to-end verifier probing a running gateway.
//!
//! Helpers must never read provider keys or the gateway config directly;
//! the gateway passes explicit, minimal arguments. Zero dependencies.

pub mod acp;
pub mod http;
pub mod json;
pub mod remote;
pub mod runner;
pub mod verify;

/// Gateway loopback address helpers should target.
pub const GATEWAY_ADDR: &str = "127.0.0.1:20200";

/// True if `addr` is a loopback socket address string ("127.0.0.1:20200",
/// "[::1]:20200", "localhost:20200"). Helpers refuse non-loopback
/// targets by default.
pub fn is_loopback_addr(addr: &str) -> bool {
    let host = addr
        .strip_prefix('[')
        .and_then(|rest| rest.split(']').next())
        .unwrap_or_else(|| addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(addr));
    host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

/// Supervision latch shared with the desktop shell's recovery logic:
/// allows up to `max_restarts` restarts inside a sliding window, with
/// exponential backoff; once the budget is exhausted the latch opens and
/// no further automatic restarts happen until manually reset.
#[derive(Debug, Clone)]
pub struct RestartLatch {
    pub max_restarts: usize,
    pub window_secs: u64,
    /// Restart timestamps (unix seconds), oldest first.
    pub history: Vec<u64>,
}

impl Default for RestartLatch {
    fn default() -> Self {
        RestartLatch { max_restarts: 5, window_secs: 600, history: Vec::new() }
    }
}

impl RestartLatch {
    /// Record a crash at `now` (unix secs). Returns the backoff to wait
    /// before restarting, or `None` if the latch is open (budget spent).
    pub fn record_crash(&mut self, now: u64) -> Option<u64> {
        self.history.retain(|&t| now.saturating_sub(t) < self.window_secs);
        if self.history.len() >= self.max_restarts {
            return None;
        }
        let attempt = self.history.len() as u32;
        self.history.push(now);
        // 1s, 2s, 4s, 8s, 16s … capped at 30s.
        Some((1u64 << attempt.min(5)).min(30))
    }

    pub fn is_open(&self, now: u64) -> bool {
        self.history
            .iter()
            .filter(|&&t| now.saturating_sub(t) < self.window_secs)
            .count()
            >= self.max_restarts
    }

    pub fn reset(&mut self) {
        self.history.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_detection() {
        assert!(is_loopback_addr("127.0.0.1:20200"));
        assert!(is_loopback_addr("127.5.0.9:20200"));
        assert!(is_loopback_addr("[::1]:20200"));
        assert!(is_loopback_addr("localhost:20200"));
        assert!(!is_loopback_addr("0.0.0.0:20200"));
        assert!(!is_loopback_addr("192.168.1.5:20200"));
        assert!(!is_loopback_addr("127.evil.example:20200"));
    }

    #[test]
    fn latch_backoff_and_budget() {
        let mut latch = RestartLatch::default();
        assert_eq!(latch.record_crash(1000), Some(1));
        assert_eq!(latch.record_crash(1002), Some(2));
        assert_eq!(latch.record_crash(1005), Some(4));
        assert_eq!(latch.record_crash(1010), Some(8));
        assert_eq!(latch.record_crash(1020), Some(16));
        assert_eq!(latch.record_crash(1040), None, "budget of 5 spent");
        assert!(latch.is_open(1040));
        // After the window passes, restarts are allowed again.
        assert_eq!(latch.record_crash(1000 + 601), Some(16));
        latch.reset();
        assert!(!latch.is_open(2000));
        assert_eq!(latch.record_crash(2000), Some(1));
    }
}
