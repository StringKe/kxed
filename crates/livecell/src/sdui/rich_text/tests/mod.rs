//! 富文本文档的合同测试：`parse` 管白名单与出错位置，`render` 管读取方法、HTML 产物与详情里的展示。

mod parse;
mod render;

use super::{RichTextDoc, RichTextErrorKind as Kind, RichTextRules};
use serde_json::{json, Value};

fn doc(content: Value) -> Value {
    json!({"type": "doc", "content": content})
}

fn paragraph(content: Value) -> Value {
    json!({"type": "paragraph", "content": content})
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn picture(token: &str, alt: &str) -> Value {
    json!({"type": "image", "attrs": {"token": token, "alt": alt, "width": 2, "height": 3}})
}

/// 只有一个段落、段落里只有一段带标记文字的文档。
fn marked(marks: Value) -> Value {
    let text = json!({"type": "text", "text": "x", "marks": marks});
    doc(json!([paragraph(json!([text]))]))
}

fn linked(attrs: Value) -> Value {
    marked(json!([{"type": "link", "attrs": attrs}]))
}

fn parsed(value: &Value) -> RichTextDoc {
    RichTextDoc::parse(value, &RichTextRules::all()).expect("the document is accepted")
}

#[track_caller]
fn rejected(value: &Value, rules: &RichTextRules) -> (Kind, String) {
    let error = RichTextDoc::parse(value, rules).expect_err("the document is rejected");
    (error.kind(), error.path().to_owned())
}

fn media(token: &str) -> Option<String> {
    Some(format!("/media/{token}"))
}

fn page(target: &str) -> Option<String> {
    Some(format!("/go/{target}"))
}
