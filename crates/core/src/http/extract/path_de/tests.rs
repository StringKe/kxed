use super::*;
use serde::Deserialize;

#[test]
fn path_deserializer_supports_i128_u128_and_vec_of_kv_pairs() {
    let neg = [(
        Box::from("n"),
        "-170141183460469231731687303715884105728".to_owned(),
    )];
    let parsed_i128 = i128::deserialize(PathDeserializer(&neg)).expect("i128");
    assert_eq!(parsed_i128, i128::MIN);

    let big = [(
        Box::from("u"),
        "340282366920938463463374607431768211455".to_owned(),
    )];
    let parsed_u128 = u128::deserialize(PathDeserializer(&big)).expect("u128");
    assert_eq!(parsed_u128, u128::MAX);

    let pairs = [
        (Box::from("tenant"), "acme".to_owned()),
        (Box::from("id"), "42".to_owned()),
    ];
    let vec_pairs =
        Vec::<(String, String)>::deserialize(PathDeserializer(&pairs)).expect("vec pairs");
    assert_eq!(
        vec_pairs,
        vec![
            ("tenant".to_owned(), "acme".to_owned()),
            ("id".to_owned(), "42".to_owned()),
        ]
    );

    let tuple = <(String, u64)>::deserialize(PathDeserializer(&pairs)).expect("tuple");
    assert_eq!(tuple, ("acme".to_owned(), 42));
}
