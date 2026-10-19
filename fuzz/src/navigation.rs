//! 站内回跳：`return_to` 查询参数来自对端，登录后经 `kxed_core::local_return_path` 校验后写进 Location，
//! Fly 子页经 `ResourceRoutes::return_to` 取回列表地址后用作导航目标与面包屑链接。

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

/// Fly 详情、编辑与新建页的查询串：`return_to` 取回的地址只能是本列表或它加查询串，同站解析后路径仍是本列表；
/// 取回的地址经 `append_return_to` 记进子页后再读一遍，得到同一个地址。
pub fn fly_return_to(data: &[u8]) -> bool {
    let Ok(query) = std::str::from_utf8(data) else {
        return false;
    };
    let routes = kxed_livecell_fly::ResourceRoutes::new(FLY_LIST);
    let index = routes.index();
    let back = routes.return_to(Some(query));
    if back == index {
        return false;
    }
    let rest = back
        .strip_prefix(&index)
        .unwrap_or_else(|| panic!("{back:?} is not under {index}"));
    assert!(rest.starts_with('?'), "{back:?}");
    assert!(back.len() <= kxed_core::MAX_RETURN_PATH_BYTES, "{back:?}");
    assert!(
        !back
            .bytes()
            .any(|byte| byte == b'#' || byte == b' ' || byte.is_ascii_control()),
        "{back:?}"
    );
    let site = Url::parse(SITE).expect("fixed site");
    let joined = site.join(&back).expect("a list address resolves");
    assert_eq!(joined.origin(), site.origin(), "{back:?} leaves the site");
    assert_eq!(joined.path(), index, "{back:?} leaves the list");
    let child = routes.append_return_to(routes.edit("1"), &back);
    let (_, child_query) = child
        .split_once('?')
        .expect("the child page records the list");
    assert_eq!(routes.return_to(Some(child_query)), back);
    true
}

const FLY_LIST: &str = "/t/acme/orders";

pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let fly = [
        "return_to=%2Ft%2Facme%2Forders%3Forders_sort%3Dtitle%26orders_page%3D2",
        "orders_page=3&return_to=%2Ft%2Facme%2Forders%3Fq%3Da%2Bb",
        "return_to=https%3A%2F%2Fevil.example%2F",
        "return_to=%2F%2Fevil.example",
        "return_to=%2F%5Cevil.example",
        "return_to=%2F%09%2Fevil.example",
        "return_to=%2Ft%2Facme%2Forders-archive",
        "return_to=%2Ft%2Facme%2Forders%23top",
        "return_to=%2Ft%2Facme%2Forders%3Fa%3D%0D%0ASet-Cookie%3Ax",
        "return_to=%2Ft%2Facme%2Forders%252F..%252F..%252Fadmin",
    ]
    .into_iter()
    .map(|seed| ("fly_return_to", seed.as_bytes().to_vec()));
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
    .chain(fly)
    .collect()
}
