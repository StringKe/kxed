//! Resource 子页的 `return_to` 与登录页共用一份恶意回跳样本：单独给出、拼在本列表地址之后或作为列表查询串的一部分，
//! 取回的都是本列表的地址，不会落到站外或别的页面。

use kxed_core::testing::HOSTILE_RETURN_PATHS;
use kxed_livecell_fly::ResourceRoutes;

const LIST: &str = "/t/acme/orders";
const ENCODED_LIST: &str = "%2Ft%2Facme%2Forders";

#[test]
fn hostile_return_addresses_fall_back_to_the_list() {
    let routes = ResourceRoutes::new(LIST);
    for hostile in HOSTILE_RETURN_PATHS {
        for query in [
            format!("return_to={hostile}"),
            format!("return_to={ENCODED_LIST}{hostile}"),
            format!("return_to={ENCODED_LIST}%2F{hostile}"),
        ] {
            assert_eq!(routes.return_to(Some(&query)), LIST, "{query}");
        }
    }
}

#[test]
fn a_hostile_value_inside_the_list_query_stays_on_the_list() {
    let routes = ResourceRoutes::new(LIST);
    for hostile in HOSTILE_RETURN_PATHS {
        let query = format!("return_to={ENCODED_LIST}%3Fnext%3D{hostile}");
        let back = routes.return_to(Some(&query));
        let rest = back.strip_prefix(LIST).expect("the list address");
        assert!(
            rest.is_empty() || rest.starts_with('?'),
            "{query} -> {back}"
        );
        let forbidden = |byte: u8| byte == b'#' || byte == b' ' || byte.is_ascii_control();
        assert!(!back.bytes().any(forbidden), "{query} -> {back}");
    }
}
