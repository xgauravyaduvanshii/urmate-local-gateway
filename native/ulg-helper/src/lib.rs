//! Native helper library for Urmate Local Gateway.
//! MIT (c) Gaurav Kumar Yadav, urmate.tech
//!
//! Scope rule: a helper binary exists only where a separate process
//! boundary is genuinely needed (child-process running with a sandboxed
//! environment, protocol bridging, remote-workspace execution). Everything
//! else belongs in the gateway crate. Helpers must never read provider
//! keys or the gateway config directly; the gateway passes explicit,
//! minimal arguments.

/// Gateway loopback address helpers should target.
pub const GATEWAY_ADDR: &str = "127.0.0.1:20200";

/// True if `addr` is a loopback socket address string ("127.0.0.1:20200",
/// "[::1]:20200"). Helpers refuse non-loopback targets by default.
pub fn is_loopback_addr(addr: &str) -> bool {
    addr.starts_with("127.") || addr.starts_with("[::1]") || addr.starts_with("localhost:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_detection() {
        assert!(is_loopback_addr("127.0.0.1:20200"));
        assert!(is_loopback_addr("[::1]:20200"));
        assert!(!is_loopback_addr("0.0.0.0:20200"));
        assert!(!is_loopback_addr("192.168.1.5:20200"));
    }
}
