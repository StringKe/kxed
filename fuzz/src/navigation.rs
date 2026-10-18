//! 登录后的站内回跳：`return_to` 查询参数来自对端，经 `kxed_core::local_return_path` 校验后写进 Location。

use url::Url;

const SITE: &str = "https://app.test/";

/// 被接受的值原样返回，按 WHATWG URL 规则相对本站解析后 origin 仍是本站；浏览器解析 Location 用同一套规则，
/// 不变式不成立就是开放重定向。
pub fn local_return_path(data: &[u8]) -> bool {
    let Ok(raw) = std::str::from_utf8(data) else {
        return false;
    };
    let Some(path) = kxed_core::local_return_path(raw) else {
        return false;
    };
    assert_eq!(path, raw);
    let site = Url::parse(SITE).expect("fixed site");
    let joined = site
        .join(path)
        .unwrap_or_else(|error| panic!("{path:?} does not resolve against the site: {error}"));
    assert_eq!(
        joined.origin(),
        site.origin(),
        "{path:?} leaves the site as {joined}"
    );
    true
}

pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    [
        "/",
        "/orders?tab=open&page=2",
        "/t/acme/文章",
        "/a/../..//evil.example",
        "/%2F%2Fevil.example",
        "//evil.example",
        "/\\evil.example",
        "/\t/evil.example",
        "https://evil.example/",
    ]
    .into_iter()
    .map(|seed| ("local_return_path", seed.as_bytes().to_vec()))
    .collect()
}
