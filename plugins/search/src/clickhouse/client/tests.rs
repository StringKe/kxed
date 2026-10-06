use super::params::{Params, ARRAY_PARAM_BYTES};

/// 服务端在 URL 解码前逐字符比较单个参数值与 `http_max_field_value_size` 的默认值。
const FIELD_VALUE_LIMIT: usize = 131_072;

fn encoded(value: &str) -> usize {
    form_urlencoded::byte_serialize(value.as_bytes())
        .map(str::len)
        .sum()
}

#[test]
fn long_and_non_ascii_values_split_into_arrays_under_the_field_value_limit() {
    let mut keys: Vec<String> = (0..500).map(|n| format!("{n:0>255}")).collect();
    keys.extend((0..200).map(|n| format!("{n}{}", "键".repeat(60))));
    let mut params = Params::default();
    let placeholders = params.arrays("String", &keys);
    let pairs = params.into_pairs();
    assert!(placeholders.len() > 1, "{} arrays", placeholders.len());
    assert_eq!(placeholders.len(), pairs.len());
    for ((name, value), placeholder) in pairs.iter().zip(&placeholders) {
        assert_eq!(
            placeholder,
            &format!("{{{}:Array(String)}}", &name["param_".len()..])
        );
        assert!(
            encoded(value) <= ARRAY_PARAM_BYTES + 6,
            "{name}: {}",
            encoded(value)
        );
        assert!(encoded(value) < FIELD_VALUE_LIMIT);
    }
    let joined: String = pairs.iter().map(|(_, value)| value.as_str()).collect();
    assert!(keys.iter().all(|key| joined.contains(&format!("'{key}'"))));
}

#[test]
fn short_values_stay_in_one_array() {
    let values: Vec<String> = (0..1_000).map(|n| n.to_string()).collect();
    let mut params = Params::default();
    assert_eq!(params.arrays("Int64", &values), vec!["{p0:Array(Int64)}"]);
    assert!(params.into_pairs()[0].1.starts_with("[0,1,2,"));
}
