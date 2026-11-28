//! 官网的首页、文档页、示例页与 404 页是可缓存的匿名首屏：响应带 `Cache-Control: public` 与 `ETag`，不发 `Set-Cookie`，带 `If-None-Match` 的条件请求回 304；浏览器与 CDN 因此能缓存它们，只读文档不会为每个读者建会话。

use anyhow::{bail, Context, Result};
use std::process::Command;

const PAGES: [&str; 5] = [
    "/",
    "/docs",
    "/docs/guide/start",
    "/examples/hello",
    "/no-such-page",
];

pub(super) fn failures(base: &str) -> Vec<String> {
    PAGES
        .iter()
        .filter_map(|path| {
            let url = format!("{base}{path}");
            check(&url).err().map(|error| format!("{url}: {error:#}"))
        })
        .collect()
}

fn check(url: &str) -> Result<()> {
    let first = fetch(url, None)?;
    let cache = first.header("cache-control").unwrap_or_default();
    if !cache.split(',').any(|part| part.trim() == "public") {
        bail!("Cache-Control is `{cache}`, expected `public`");
    }
    if let Some(cookie) = first.header("set-cookie") {
        bail!("answered Set-Cookie `{cookie}`; a cacheable page must not create a session");
    }
    let Some(etag) = first.header("etag") else {
        bail!("answered without ETag");
    };
    let again = fetch(url, Some(etag))?;
    if again.status != 304 {
        bail!("If-None-Match answered {}, expected 304", again.status);
    }
    Ok(())
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
}

impl Reply {
    fn parse(dump: &str) -> Result<Self> {
        let mut lines = dump.lines();
        let status = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .context("curl printed no status line")?;
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        Ok(Self { status, headers })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, value)| value.as_str())
    }
}

/// 不跟随跳转、不带 cookie：要核对的就是首次到达的读者拿到什么。
fn fetch(url: &str, if_none_match: Option<&str>) -> Result<Reply> {
    let mut command = Command::new("curl");
    command
        .args(["--silent", "--show-error", "--max-time", "60"])
        .args(["--retry", "3", "--retry-delay", "2"])
        .args(["--header", "X-Forwarded-For: 203.0.113.1"])
        .args(["--header", "X-Forwarded-Proto: https"]);
    if let Some(etag) = if_none_match {
        command.args(["--header", &format!("If-None-Match: {etag}")]);
    }
    let output = command
        .args(["--dump-header", "-", "--output", "/dev/null", url])
        .output()
        .context("could not run curl")?;
    if !output.status.success() {
        bail!(
            "curl failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Reply::parse(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(test)]
mod tests {
    use super::Reply;

    #[test]
    fn a_header_dump_gives_the_status_and_lowercase_names() {
        let reply = Reply::parse(
            "HTTP/2 200 \r\nCache-Control: public, max-age=300\r\nETag: \"abc\"\r\n\r\n",
        )
        .unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(reply.header("cache-control"), Some("public, max-age=300"));
        assert_eq!(reply.header("etag"), Some("\"abc\""));
        assert_eq!(reply.header("set-cookie"), None);
    }
}
