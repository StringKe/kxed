//! 编辑页的「未保存」按值判定：每个改值的 `$field.*` 动作都让表单进入未保存，改回装载时的取值即撤销；
//! 向导翻步与步骤签只移动视图位置，不算改动。

use crate::fly::resource::{
    EditPage, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::{
    Builder, BuilderType, CheckboxList, CheckboxOption, DateTimePicker, FileUpload, KeyValue,
    LivecellRuntime, MemoryRecords, RecordPage, RecordSource, Repeater, Schema, Select,
    SelectOption, Step, TableQuery, TagsInput, TextInput, Viewer, Wizard,
};
use serde_json::{json, Value};

const UNSAVED: &str = "data-kxed-unsaved";

#[derive(Clone)]
struct Gear;

fn file(name: &str) -> Value {
    json!({"token": format!("uploads/{name}"), "name": name, "content_type": "text/plain", "size": 1})
}

impl ResourceContract for Gear {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Gear".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/gear")
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("title"))
            .component(
                Select::make("status")
                    .options([SelectOption::new("a", "A"), SelectOption::new("b", "B")]),
            )
            .component(
                Select::make("picks")
                    .multiple()
                    .options([SelectOption::new("x", "X"), SelectOption::new("y", "Y")]),
            )
            .component(
                CheckboxList::make("checks")
                    .options([CheckboxOption::new("x", "X"), CheckboxOption::new("y", "Y")]),
            )
            .component(DateTimePicker::make("due"))
            .component(
                Repeater::make("lines")
                    .cloneable()
                    .schema([TextInput::make("sku")]),
            )
            .component(KeyValue::make("headers"))
            .component(TagsInput::make("labels"))
            .component(
                Builder::make("blocks").types([BuilderType::new("hero", "Hero")
                    .schema(Schema::new().component(TextInput::make("headline")))]),
            )
            .component(FileUpload::make("files").multiple().unverified_tokens())
            .component(Wizard::make("flow").steps([
                Step::make("One").schema(Schema::new().component(TextInput::make("note"))),
                Step::make("Two"),
            ]))
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(MemoryRecords::new(vec![record()]).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(record())
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

fn record() -> Value {
    json!({
        "id": 1,
        "title": "T",
        "status": "a",
        "picks": ["x"],
        "checks": ["x"],
        "due": "2026-01-01T09:30",
        "lines": [{"id": "1", "sku": "A"}, {"id": "2", "sku": "B"}],
        "headers": [{"key": "k", "value": "v"}],
        "labels": ["red"],
        "blocks": [{"id": "1", "kind": "hero", "headline": "H"}],
        "files": [file("a.txt")],
        "note": "",
    })
}

fn runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime
        .page(Gear::routes().edit_pattern(), || EditPage::make(Gear))
        .expect("edit route");
    runtime
}

type Call = (&'static str, Value);

/// 每一行：改值的动作，以及把取值改回装载时的动作（`None` 表示界面上没有对应的还原操作）。
fn value_actions() -> Vec<(&'static str, Call, Option<Call>)> {
    vec![
        (
            "Select",
            ("$field.select", json!(["status", "b"])),
            Some(("$field.select", json!(["status", "a"]))),
        ),
        (
            "multiple Select",
            ("$field.toggle", json!(["picks", "y"])),
            Some(("$field.toggle", json!(["picks", "y"]))),
        ),
        (
            "date",
            ("$field.date", json!(["due", "2026-01-02"])),
            Some(("$field.date", json!(["due", "2026-01-01"]))),
        ),
        (
            "Repeater add",
            ("$field.add", json!(["lines"])),
            Some(("$field.remove", json!(["lines", 2]))),
        ),
        (
            "Repeater remove",
            ("$field.remove", json!(["lines", 1])),
            None,
        ),
        (
            "Repeater reorder",
            ("$field.reorder", json!(["lines", 0, 1])),
            Some(("$field.reorder", json!(["lines", 1, -1]))),
        ),
        (
            "Repeater duplicate",
            ("$field.duplicate", json!(["lines", 0])),
            Some(("$field.remove", json!(["lines", 2]))),
        ),
        (
            "KeyValue add",
            ("$field.add", json!(["headers"])),
            Some(("$field.remove", json!(["headers", 1]))),
        ),
        (
            "KeyValue remove",
            ("$field.remove", json!(["headers", 0])),
            None,
        ),
        (
            "TagsInput",
            ("$field.remove", json!(["labels", 0])),
            Some(("$field.select", json!(["labels", ["red"]]))),
        ),
        (
            "Builder add",
            ("$field.add", json!(["blocks", {"kind": "hero"}])),
            Some(("$field.remove", json!(["blocks", 1]))),
        ),
        (
            "FileUpload append",
            ("$field.append", json!(["files", [file("b.txt")]])),
            Some(("$field.remove", json!(["files", 1]))),
        ),
        (
            "FileUpload remove",
            ("$field.remove", json!(["files", 0])),
            None,
        ),
    ]
}

async fn call(page: &mut crate::testing::LiveTest<'_>, (method, params): &Call) {
    let params = params.as_array().expect("params").clone();
    let reply = page.call(method, params).await.expect("call");
    assert!(reply.error.is_none(), "{method}: {:?}", reply.error);
}

#[tokio::test]
async fn every_value_action_marks_the_form_unsaved_and_reverting_it_clears_the_mark() {
    let runtime = runtime();
    for (name, change, revert) in value_actions() {
        let mut page = runtime
            .test("/gear/1/edit", Viewer::anonymous())
            .await
            .unwrap();
        page.assert_dont_see(UNSAVED);
        call(&mut page, &change).await;
        assert!(
            page.html().contains(UNSAVED),
            "{name} did not mark the form unsaved"
        );
        if let Some(revert) = revert {
            call(&mut page, &revert).await;
            assert!(
                !page.html().contains(UNSAVED),
                "{name} stayed unsaved after reverting: {}",
                page.html()
            );
        }
    }
}

#[tokio::test]
async fn typing_back_the_loaded_value_clears_the_unsaved_mark() {
    let runtime = runtime();
    let mut page = runtime
        .test("/gear/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    page.set("field:title", "Changed").sync().await.unwrap();
    page.assert_see(UNSAVED);
    page.set("field:title", "T").sync().await.unwrap();
    page.assert_dont_see(UNSAVED);
    // 原本为空的字段输入后又清空，提交面上仍是空值。
    page.set("field:note", "x").sync().await.unwrap();
    page.assert_see(UNSAVED);
    page.set("field:note", "").sync().await.unwrap();
    page.assert_dont_see(UNSAVED);
    // CheckboxList 由勾选框整组回传。
    page.set("field:checks", json!(["x", "y"]))
        .sync()
        .await
        .unwrap();
    page.assert_see(UNSAVED);
    page.set("field:checks", json!(["x"])).sync().await.unwrap();
    page.assert_dont_see(UNSAVED);
}

#[tokio::test]
async fn wizard_steps_move_the_view_without_marking_the_form_unsaved() {
    let runtime = runtime();
    let mut page = runtime
        .test("/gear/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    for (method, params) in [
        ("$field.next", json!(["flow"])),
        ("$field.prev", json!(["flow"])),
        ("$field.select", json!(["flow", 1])),
    ] {
        call(&mut page, &(method, params)).await;
        assert!(
            !page.html().contains(UNSAVED),
            "{method} marked the form unsaved"
        );
    }
}
