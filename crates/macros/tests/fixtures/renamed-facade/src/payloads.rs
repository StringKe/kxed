//! 本包没有直接依赖 serde，prelude 的 derive 必须经改名后的 facade 找到它。
use backend::prelude::{Deserialize, Serialize};
use backend::serde_json::{self, json};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Order {
    order_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(rename = "lines")]
    items: Vec<Line>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Line(String, u32);

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Change {
    Created,
    Renamed { from: String, to: String },
    Moved(u32),
}

#[derive(Serialize)]
pub struct Borrowed<'a, T> {
    label: &'a str,
    value: T,
}

pub fn round_trips() {
    let order = Order {
        order_id: 7,
        note: None,
        items: vec![Line("pen".to_owned(), 2)],
    };
    let encoded = serde_json::to_value(&order).unwrap();
    assert_eq!(encoded, json!({ "orderId": 7, "lines": [["pen", 2]] }));
    assert_eq!(serde_json::from_value::<Order>(encoded).unwrap(), order);
    assert!(
        serde_json::from_value::<Order>(json!({ "orderId": 1, "lines": [], "extra": 0 })).is_err()
    );

    let change = Change::Renamed {
        from: "a".to_owned(),
        to: "b".to_owned(),
    };
    let encoded = serde_json::to_value(&change).unwrap();
    assert_eq!(
        encoded,
        json!({ "kind": "renamed", "data": { "from": "a", "to": "b" } })
    );
    assert_eq!(serde_json::from_value::<Change>(encoded).unwrap(), change);
    assert_eq!(
        serde_json::to_value(Change::Created).unwrap(),
        json!({ "kind": "created" })
    );
    assert_eq!(
        serde_json::from_value::<Change>(json!({ "kind": "moved", "data": 3 })).unwrap(),
        Change::Moved(3)
    );

    let borrowed = Borrowed {
        label: "total",
        value: 3_u8,
    };
    assert_eq!(
        serde_json::to_value(&borrowed).unwrap(),
        json!({ "label": "total", "value": 3 })
    );
}
