//! 出站请求的脱敏定位标签：只保留方法、host 与类似英文词/数字的路径段，剥离 query、凭据与随机令牌段。

use reqwest::Method;

const MAX_WORD_BYTES: usize = 15;
/// 英文词里连续的辅音字母（`y` 计作元音）很少超过 4 个。
const MAX_CONSONANT_RUN: usize = 4;

/// 日志与错误里的定位只到 host 与路径模板：query 可能带签名或令牌，webhook 也常把令牌放进路径段。
pub(super) fn target_of(method: &Method, url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let path: String = match url.path_segments() {
        Some(segments) => segments
            .map(|segment| format!("/{}", path_template(segment)))
            .collect(),
        None => "/{redacted}".to_owned(),
    };
    format!("{method} {host}{port}{path}")
}

/// 保留像英文词的小写词段、数字 id 与 `v1`、`sha256` 这类短段；令牌多是长串、大小写混合、带编码字符或字母数字交错，只记长度。
fn path_template(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let words = bytes.len() <= 32 && segment.split(['-', '_', '.']).all(looks_like_word);
    let id = !bytes.is_empty() && bytes.len() <= 20 && bytes.iter().all(u8::is_ascii_digit);
    let version = bytes.len() <= 8
        && bytes.iter().any(u8::is_ascii_digit)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && alternations(bytes) <= 1
        && segment
            .split(|character: char| character.is_ascii_digit())
            .all(looks_like_word);
    if words || id || version {
        segment.to_owned()
    } else {
        format!("{{{} bytes}}", bytes.len())
    }
}

/// 全小写且不超过 15 个字母；5 个字母以上的还要至少五分之一是元音、连续辅音不超过 4 个，随机小写串多数过不了。
fn looks_like_word(part: &str) -> bool {
    let bytes = part.as_bytes();
    if bytes.len() > MAX_WORD_BYTES || !bytes.iter().all(u8::is_ascii_lowercase) {
        return false;
    }
    if bytes.len() < 5 {
        return true;
    }
    let vowel = |byte: &u8| matches!(byte, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
    let vowels = bytes.iter().filter(|&byte| vowel(byte)).count();
    let longest = bytes.split(vowel).map(<[u8]>::len).max().unwrap_or(0);
    vowels * 5 >= bytes.len() && longest <= MAX_CONSONANT_RUN
}

/// 字母与数字之间切换的次数：`sha256` 是 1，`3f2a9c0d` 是 7。
fn alternations(bytes: &[u8]) -> usize {
    bytes
        .windows(2)
        .filter(|pair| pair[0].is_ascii_digit() != pair[1].is_ascii_digit())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_keep_host_and_path_but_drop_query_and_credentials() {
        let url =
            reqwest::Url::parse("https://user:secret@api.example.com/v1/rate?token=abc").unwrap();
        assert_eq!(target_of(&Method::GET, &url), "GET api.example.com/v1/rate");
    }

    #[test]
    fn path_segments_that_look_like_tokens_keep_only_their_length() {
        let cases = [
            (
                "https://hooks.slack.com/services/T0AB12CD3/B0EF45GH6/xYz9AbCdEfGhIjKlMnOpQrSt",
                "POST hooks.slack.com/services/{9 bytes}/{9 bytes}/{24 bytes}",
            ),
            (
                "https://discord.com:8443/api/webhooks/123456789012345678/AbC-dEf_ghI",
                "POST discord.com:8443/api/webhooks/123456789012345678/{11 bytes}",
            ),
            (
                "https://api.telegram.org/bot123456:ABC-DEF/sendMessage",
                "POST api.telegram.org/{17 bytes}/{11 bytes}",
            ),
            (
                "https://example.com/hooks/3f2a9c0d1e7b4a5f",
                "POST example.com/hooks/{16 bytes}",
            ),
            (
                "https://example.com/hooks/qwhzkfmrtpxbnlvd/notifications",
                "POST example.com/hooks/{16 bytes}/notifications",
            ),
            (
                "https://api.example.com/v1/payment_intents/checkout-sessions",
                "POST api.example.com/v1/payment_intents/checkout-sessions",
            ),
            ("https://example.com/", "POST example.com/"),
            (
                "https://example.com/hooks/abcdefghijklmno-pqrstuvwxyzabcd",
                "POST example.com/hooks/{31 bytes}",
            ),
            (
                "https://example.com/hooks/3f2a9c0d/kqzvhtrw",
                "POST example.com/hooks/{8 bytes}/{8 bytes}",
            ),
            (
                "https://api.example.com/v2/oauth2/sha256/index.html",
                "POST api.example.com/v2/oauth2/sha256/index.html",
            ),
        ];
        for (url, target) in cases {
            let url = reqwest::Url::parse(url).unwrap();
            assert_eq!(target_of(&Method::POST, &url), target);
        }
    }
}
