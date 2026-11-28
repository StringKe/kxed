use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;

pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    /// `headers` 按名字去重只留最后一条，同一响应可以设置多个 cookie，这里保留全部原文。
    pub set_cookies: Vec<String>,
    pub body: Vec<u8>,
}

pub(crate) fn parse(raw: &[u8]) -> Result<Response> {
    let split = find(raw, b"\r\n\r\n").context("HTTP response omitted header terminator")?;
    let head = std::str::from_utf8(&raw[..split]).context("HTTP headers were not UTF-8")?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .context("HTTP response omitted status")?
        .parse::<u16>()
        .context("HTTP response had invalid status")?;
    let mut chunked = false;
    let mut content_length = None;
    let mut headers = BTreeMap::new();
    let mut set_cookies = Vec::new();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .context("HTTP response contained a malformed header")?;
        if name.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            chunked = true;
        }
        if name.eq_ignore_ascii_case("content-length") {
            content_length = Some(value.trim().parse::<usize>()?);
        }
        if name.eq_ignore_ascii_case("set-cookie") {
            set_cookies.push(value.trim().to_owned());
        }
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    let wire_body = &raw[split + 4..];
    let body = if chunked {
        decode_chunked(wire_body)?
    } else if let Some(length) = content_length {
        ensure!(wire_body.len() == length, "HTTP body length differed");
        wire_body.to_vec()
    } else {
        wire_body.to_vec()
    };
    Ok(Response {
        status,
        headers,
        set_cookies,
        body,
    })
}

fn decode_chunked(mut input: &[u8]) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    loop {
        let end = find(input, b"\r\n").context("chunk omitted size terminator")?;
        let size_text = std::str::from_utf8(&input[..end])?
            .split(';')
            .next()
            .unwrap_or_default();
        let size = usize::from_str_radix(size_text.trim(), 16)?;
        input = &input[end + 2..];
        if size == 0 {
            ensure!(
                input.starts_with(b"\r\n"),
                "chunked body omitted terminator"
            );
            return Ok(output);
        }
        let chunk_end = size.checked_add(2).context("HTTP chunk size overflowed")?;
        if input.len() < chunk_end || &input[size..chunk_end] != b"\r\n" {
            bail!("chunked HTTP body was truncated");
        }
        output.extend_from_slice(&input[..size]);
        input = &input[chunk_end..];
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_normalized_headers_and_body() {
        let response =
            parse(b"HTTP/1.1 200 OK\r\nX-Kxed-Mapper-Pids: 2\r\nContent-Length: 3\r\n\r\nok\n")
                .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.headers.get("x-kxed-mapper-pids").unwrap(), "2");
        assert_eq!(response.body, b"ok\n");
    }

    #[test]
    fn rejects_chunk_size_overflow() {
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n";
        assert!(parse(response).is_err());
    }

    #[test]
    fn rejects_malformed_headers_and_body_length() {
        let malformed = b"HTTP/1.1 200 OK\r\ninvalid\r\n\r\n";
        assert!(parse(malformed).is_err());
        let extra = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokx";
        assert!(parse(extra).is_err());
    }
}
