use std::{collections::BTreeMap, net::SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(super) struct Browser {
    address: SocketAddr,
    cookies: BTreeMap<String, String>,
}

impl Browser {
    pub fn new(address: SocketAddr) -> Self {
        Self {
            address,
            cookies: BTreeMap::new(),
        }
    }

    pub fn cookie(&self) -> String {
        self.cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub async fn request(&mut self, method: &str, path: &str, body: &str) -> (u16, String) {
        let (status, _, body) = self
            .send(method, path, "application/x-www-form-urlencoded", body)
            .await;
        (status, body)
    }

    /// 返回状态码、原始响应头与正文。
    pub async fn send(
        &mut self,
        method: &str,
        path: &str,
        content_type: &str,
        body: &str,
    ) -> (u16, String, String) {
        self.send_with_headers(
            method,
            path,
            &self.address.to_string(),
            &[],
            content_type,
            body,
        )
        .await
    }

    pub async fn send_with_headers(
        &mut self,
        method: &str,
        path: &str,
        host: &str,
        extra_headers: &[(&str, &str)],
        content_type: &str,
        body: &str,
    ) -> (u16, String, String) {
        let mut stream = tokio::net::TcpStream::connect(self.address).await.unwrap();
        let mut extra = String::new();
        for (name, value) in extra_headers {
            extra.push_str(&format!("{name}: {value}\r\n"));
        }
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nCookie: {}\r\n{extra}Content-Type: {content_type}\r\nContent-Length: {}\r\n\r\n{body}",
            self.cookie(),
            body.len(),
        );
        // 服务端可能在请求体写完前就应答并关闭（413），写入失败时仍读取已到达的响应。
        let _ = stream.write_all(request.as_bytes()).await;
        let mut bytes = Vec::new();
        let mut chunk = vec![0_u8; 8192];
        while let Ok(read) = stream.read(&mut chunk).await {
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..read]);
        }
        let text = String::from_utf8(bytes).unwrap();
        let (headers, body) = text.split_once("\r\n\r\n").unwrap();
        let status = headers
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        for (name, value) in headers.lines().filter_map(|line| line.split_once(':')) {
            if name.eq_ignore_ascii_case("set-cookie") {
                let (name, value) = value
                    .trim()
                    .split(';')
                    .next()
                    .unwrap()
                    .split_once('=')
                    .unwrap();
                self.cookies.insert(name.to_string(), value.to_string());
            }
        }
        (status, headers.to_ascii_lowercase(), body.to_string())
    }

    pub async fn login(&mut self) {
        let (status, page) = self.request("GET", "/account/login", "").await;
        assert_eq!(status, 200);
        let body = format!("csrf={}&username=alice&password=test-password", csrf(&page));
        assert_eq!(self.request("POST", "/account/login", &body).await.0, 303);
    }

    pub async fn logout(&mut self) {
        let (status, page) = self.request("GET", "/account/profile", "").await;
        assert_eq!(status, 200);
        let body = format!("csrf={}", csrf(&page));
        assert_eq!(self.request("POST", "/account/logout", &body).await.0, 303);
    }
}

pub(super) fn attribute(html: &str, name: &str) -> String {
    html.split_once(&format!("{name}=\""))
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
        .to_string()
}

pub(super) fn csrf(html: &str) -> String {
    let input = html
        .split("<input")
        .filter_map(|part| part.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("name=\"csrf\""))
        .expect("CSRF input");
    attribute(input, "value")
}
