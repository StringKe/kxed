use kxed::prelude::*;

#[event]
struct Flattened {
    id: u32,
    #[serde(flatten)]
    extra: std::collections::BTreeMap<String, String>,
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Skipped {
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

fn main() {}
