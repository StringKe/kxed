use super::targets;
use reqwest::redirect::{Action, Attempt, Policy};

/// 重定向链上的一跳最多跟随的次数，与浏览器的量级相同。
const MAX_REDIRECTS: usize = 10;

/// 单次出站 HTTP 请求的重定向策略；缺省为 [`Self::SameOrigin`]，保持既有默认行为。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RedirectPolicy {
    /// 只在与上一跳同一 origin 内跟随重定向，另放行同 host 默认端口从 `http` 升到 `https`（最多 10 跳）。
    #[default]
    SameOrigin,
    /// 不跟随任何 3xx 重定向，原样返回给调用方。
    None,
    /// 最多跟随指定跳数的重定向（配合 `only_public_targets` 时每跳都要求公网目标）。
    Limited(usize),
}

impl RedirectPolicy {
    /// IP 字面量不经 resolver，仅限公网时跨源的下一跳要在这里判定；`SameOrigin` 不换 host，首个地址的判定已覆盖。
    pub(super) fn to_reqwest_policy(self, public_only: bool) -> Policy {
        match self {
            Self::SameOrigin => Policy::custom(same_origin),
            Self::None => Policy::none(),
            Self::Limited(max) if public_only => {
                Policy::custom(move |attempt| match targets::check_literal(attempt.url()) {
                    Ok(()) => Policy::limited(max).redirect(attempt),
                    Err(rejected) => attempt.error(rejected),
                })
            }
            Self::Limited(max) => Policy::limited(max),
        }
    }
}

/// 只在与上一跳同一 origin 内跟随重定向，另外放行同 host 默认端口从 `http` 升到 `https`；跨 origin 或降级的 3xx 原样返回给调用方。
pub(super) fn same_origin(attempt: Attempt<'_>) -> Action {
    if !allows_redirect(attempt.previous(), attempt.url()) {
        return attempt.stop();
    }
    attempt.follow()
}

fn allows_redirect(previous: &[reqwest::Url], next: &reqwest::Url) -> bool {
    if previous.len() > MAX_REDIRECTS {
        return false;
    }
    previous.last().is_some_and(|prev| {
        let upgraded = prev.scheme() == "http"
            && prev.port().is_none()
            && next.scheme() == "https"
            && next.port().is_none()
            && prev.host_str() == next.host_str();
        next.origin() == prev.origin() || upgraded
    })
}

#[cfg(test)]
mod tests {
    use super::allows_redirect;
    use reqwest::Url;

    fn url(raw: &str) -> Url {
        Url::parse(raw).unwrap()
    }

    #[test]
    fn redirects_compare_against_last_hop_and_forbid_non_default_port_upgrades() {
        assert!(allows_redirect(
            &[url("http://example.com/a")],
            &url("https://example.com/b")
        ));
        assert!(
            !allows_redirect(
                &[url("http://example.com/a"), url("https://example.com/b")],
                &url("http://example.com/c")
            ),
            "downgrade after upgrade must be stopped"
        );
        assert!(
            !allows_redirect(
                &[url("http://example.com:8080/a")],
                &url("https://example.com/b")
            ),
            "non-default http port must not cross to https:443"
        );
        assert!(
            !allows_redirect(
                &[url("http://example.com/a")],
                &url("https://example.com:8443/b")
            ),
            "upgrade to non-default https port must be stopped"
        );
        assert!(allows_redirect(
            &[url("http://example.com:8080/a")],
            &url("http://example.com:8080/b")
        ));
    }
}
