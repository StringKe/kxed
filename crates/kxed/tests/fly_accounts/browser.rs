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
        let mut stream = tokio::net::TcpStream::connect(self.address).await.unwrap();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nCookie: {}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            self.address, self.cookie(), body.len(),
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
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
        (status, body.to_string())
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

fn csrf(html: &str) -> String {
    let input = html
        .split("<input")
        .filter_map(|part| part.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("name=\"csrf\""))
        .expect("CSRF input");
    attribute(input, "value")
}
