//! 带 cookie jar 的阻塞 HTTP 客户端，按浏览器的方式走 Fly 账户表单：先 GET 取 CSRF，再提交。

use crate::protocol::http::{self, Response};
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// debug 构建里一次 argon2 校验要数百毫秒，排队时更久；读超时按最慢的登录留足余量。
const READ_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone)]
pub struct Browser {
    pub port: u16,
    cookies: BTreeMap<String, String>,
}

impl Browser {
    pub fn new(port: u16) -> Self {
        Self {
            port,
            cookies: BTreeMap::new(),
        }
    }

    pub fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn request(
        &mut self,
        method: &str,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Response> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port))
            .with_context(|| format!("could not connect to node on {}", self.port))?;
        stream.set_read_timeout(Some(READ_TIMEOUT))?;
        stream.set_write_timeout(Some(READ_TIMEOUT))?;
        let mut head =
            format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
        if !self.cookies.is_empty() {
            head.push_str(&format!("Cookie: {}\r\n", self.cookie_header()));
        }
        // 与浏览器一致：非安全方法带同源 Origin，带 Cookie 却缺 Origin 的写请求会被 CSRF 判定拒绝。
        if !matches!(method, "GET" | "HEAD") {
            head.push_str("Origin: http://127.0.0.1\r\n");
        }
        if !body.is_empty() {
            head.push_str(&format!(
                "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes())?;
        stream.write_all(body)?;
        stream.flush()?;
        let mut raw = Vec::new();
        stream
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut raw)
            .with_context(|| format!("reading {method} {path} from {}", self.port))?;
        ensure!(
            raw.len() as u64 <= MAX_RESPONSE_BYTES,
            "{method} {path} response exceeded 4 MiB"
        );
        let response = http::parse(&raw)?;
        for cookie in &response.set_cookies {
            self.store_cookie(cookie);
        }
        Ok(response)
    }

    fn store_cookie(&mut self, header: &str) {
        let mut parts = header.split(';');
        let Some((name, value)) = parts.next().and_then(|pair| pair.trim().split_once('=')) else {
            return;
        };
        let expired = parts.any(|attribute| attribute.trim().eq_ignore_ascii_case("max-age=0"));
        if value.is_empty() || expired {
            self.cookies.remove(name);
        } else {
            self.cookies.insert(name.to_owned(), value.to_owned());
        }
    }

    pub fn get(&mut self, path: &str) -> Result<Response> {
        self.request("GET", path, "", &[])
    }

    pub fn get_text(&mut self, path: &str) -> Result<(u16, String)> {
        let response = self.get(path)?;
        Ok((response.status, String::from_utf8(response.body)?))
    }

    pub fn livecell(&mut self, body: &str) -> Result<Response> {
        self.request("POST", "/_livecell", "application/json", body.as_bytes())
    }

    /// 先 GET 表单页拿到当前 session 的 CSRF，再以 urlencoded 表单提交。
    pub fn submit(
        &mut self,
        page: &str,
        action: &str,
        fields: &[(&str, &str)],
    ) -> Result<Response> {
        let (status, html) = self.get_text(page)?;
        ensure!(status == 200, "GET {page} returned {status}: {html}");
        let csrf = csrf(&html)?;
        let mut body = format!("csrf={}", encode(&csrf));
        for (name, value) in fields {
            body.push_str(&format!("&{name}={}", encode(value)));
        }
        self.request(
            "POST",
            action,
            "application/x-www-form-urlencoded",
            body.as_bytes(),
        )
    }

    pub fn login(&mut self, username: &str, password: &str) -> Result<Response> {
        self.submit(
            "/account/login",
            "/account/login",
            &[("username", username), ("password", password)],
        )
    }

    pub fn challenge(&mut self, code: &str) -> Result<Response> {
        self.submit(
            "/account/challenge",
            "/account/challenge",
            &[("code", code)],
        )
    }

    pub fn select_tenant(&mut self, tenant: &str) -> Result<Response> {
        self.submit("/account/profile", "/account/tenant", &[("tenant", tenant)])
    }

    /// 完整登录：密码、可选的两步验证、选租户，每一步都必须是 303 跳转到预期位置。示例账户都只属于一个租户，
    /// 登录完成即进入它；之后再经账户页提交一次切换，覆盖确认表单那条路径。
    pub fn sign_in(
        &mut self,
        username: &str,
        password: &str,
        code: Option<&str>,
        tenant: &str,
    ) -> Result<()> {
        let home = format!("/t/{tenant}/orders");
        let login = self.login(username, password)?;
        let expected: &str = if code.is_some() {
            "/account/challenge"
        } else {
            &home
        };
        expect_redirect(&login, expected, &format!("{username} login"))?;
        if let Some(code) = code {
            let challenge = self.challenge(code)?;
            expect_redirect(&challenge, &home, &format!("{username} challenge"))?;
        }
        let selected = self.select_tenant(tenant)?;
        expect_redirect(
            &selected,
            &format!("/t/{tenant}/orders"),
            &format!("{username} tenant"),
        )
    }
}

pub fn expect_redirect(response: &Response, location: &str, step: &str) -> Result<()> {
    let actual = response.headers.get("location").map(String::as_str);
    if response.status == 303 && actual == Some(location) {
        return Ok(());
    }
    bail!(
        "{step} returned {} to {actual:?}, expected 303 to {location}: {}",
        response.status,
        String::from_utf8_lossy(&response.body)
    )
}

fn csrf(html: &str) -> Result<String> {
    let input = html
        .split("<input")
        .filter_map(|part| part.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("name=\"csrf\""))
        .context("form page has no CSRF input")?;
    attribute(input, "value").context("CSRF input has no value")
}

pub fn attribute(html: &str, name: &str) -> Option<String> {
    let after = html.split_once(&format!("{name}=\""))?.1;
    Some(after.split_once('"')?.0.to_owned())
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
