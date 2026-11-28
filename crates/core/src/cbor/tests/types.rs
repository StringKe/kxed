use bytes::Bytes;
use ciborium::Value;
use proptest::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(super) struct Plain {
    pub(super) id: u64,
    name: String,
    flag: bool,
    ratio: f64,
    narrow: f32,
    opt: Option<String>,
    list: Vec<u32>,
    map: BTreeMap<String, i64>,
    raw: Bytes,
    pair: (u8, i16),
    letter: char,
    nothing: (),
    wrapped: Wrapped,
    signed: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(super) struct Wrapped(u32);

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(super) enum Shape {
    Unit,
    Newtype(i64),
    Tuple(u8, String),
    Struct { wide: i128, big: Option<u128> },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(super) struct Lenient {
    #[serde(default)]
    x: u8,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub(super) struct Added {
    pub(super) id: u64,
    #[serde(default)]
    pub(super) extra: Vec<String>,
}

pub(super) fn plain() -> impl Strategy<Value = Plain> {
    let first = (
        any::<u64>(),
        ".{0,24}",
        any::<bool>(),
        any::<f64>(),
        any::<f32>(),
        proptest::option::of(".{0,8}"),
        proptest::collection::vec(any::<u32>(), 0..30),
    );
    let second = (
        proptest::collection::btree_map(".{0,6}", any::<i64>(), 0..4),
        proptest::collection::vec(any::<u8>(), 0..40),
        (any::<u8>(), any::<i16>()),
        any::<char>(),
        any::<u32>(),
        any::<i32>(),
    );
    (first, second).prop_map(
        |(
            (id, name, flag, ratio, narrow, opt, list),
            (map, raw, pair, letter, wrapped, signed),
        )| Plain {
            id,
            name,
            flag,
            ratio,
            narrow,
            opt,
            list,
            map,
            raw: Bytes::from(raw),
            pair,
            letter,
            nothing: (),
            wrapped: Wrapped(wrapped),
            signed,
        },
    )
}

pub(super) fn shape() -> impl Strategy<Value = Shape> {
    prop_oneof![
        Just(Shape::Unit),
        any::<i64>().prop_map(Shape::Newtype),
        (any::<u8>(), ".{0,12}").prop_map(|(a, b)| Shape::Tuple(a, b)),
        (any::<i128>(), proptest::option::of(any::<u128>()))
            .prop_map(|(wide, big)| Shape::Struct { wide, big }),
    ]
}

pub(super) fn value(tags: bool) -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|x| Value::Integer(x.into())),
        any::<u64>().prop_map(|x| Value::Integer(x.into())),
        any::<f64>().prop_map(Value::Float),
        proptest::collection::vec(any::<u8>(), 0..16).prop_map(Value::Bytes),
        ".{0,12}".prop_map(Value::Text),
    ];
    leaf.prop_recursive(4, 40, 4, move |inner| {
        let tagged =
            (any::<u64>(), inner.clone()).prop_map(|(tag, inner)| Value::Tag(tag, Box::new(inner)));
        let plain = prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            proptest::collection::vec((inner.clone(), inner), 0..3).prop_map(Value::Map),
        ];
        if tags {
            prop_oneof![plain, tagged].boxed()
        } else {
            plain.boxed()
        }
    })
}
