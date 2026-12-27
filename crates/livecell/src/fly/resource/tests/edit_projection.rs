//! K-009：编辑投影补齐同一父级下 Edit 声明的兄弟叶子字段，排除未声明与敏感列，保留显式覆写、空值与脱敏，且保存不丢失未触碰字段。

use crate::fly::resource::{FormScope, ResourceAccess, ResourceContract, ResourceError};
use crate::sdui::schema::Schema;
use crate::sdui::{TextInput, Viewer};
use serde_json::{Value, json};

struct EditNestedMembers;

impl ResourceContract for EditNestedMembers {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "成员".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("profile.name"))
    }

    fn form_for(&self, scope: FormScope) -> Schema {
        match scope {
            FormScope::Edit => Self::form()
                .component(TextInput::make("profile.note"))
                .component(TextInput::make("profile.deep.tag"))
                .component(TextInput::make("profile.secret").sensitive())
                .component(TextInput::make("top_extra")),
            _ => Self::form(),
        }
    }
}

#[test]
fn edit_record_value_fills_declared_nested_siblings_and_excludes_undeclared_and_sensitive() {
    let raw = json!({
        "id": 1,
        "top_extra": "顶层扩展",
        "profile": {
            "name": "甲",
            "note": "需跟进",
            "deep": {"tag": "vip", "hidden": "no"},
            "secret": "s3cr3t",
            "internal": 1
        }
    });
    let schema = EditNestedMembers.form_for(FormScope::Edit).project(&raw);
    let edit = EditNestedMembers.edit_record_value(&raw);
    assert_eq!(schema["profile"]["note"], json!("需跟进"));
    assert_eq!(edit["id"], json!(1));
    assert_eq!(edit["top_extra"], json!("顶层扩展"));
    assert_eq!(edit["profile"]["name"], json!("甲"));
    assert_eq!(edit["profile"]["note"], json!("需跟进"));
    assert_eq!(edit["profile"]["deep"]["tag"], json!("vip"));
    assert!(edit["profile"].get("internal").is_none());
    assert!(edit["profile"].get("secret").is_none());
    assert!(edit["profile"]["deep"].get("hidden").is_none());
}

struct OverriddenEditMembers;

impl ResourceContract for OverriddenEditMembers {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "覆写成员".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("top_name"))
            .component(TextInput::make("profile.name"))
    }

    fn form_for(&self, scope: FormScope) -> Schema {
        match scope {
            FormScope::Edit => Self::form()
                .component(TextInput::make("top_extra"))
                .component(TextInput::make("profile.note"))
                .component(TextInput::make("profile.empty_str"))
                .component(TextInput::make("profile.null_val"))
                .component(TextInput::make("profile.masked"))
                .component(TextInput::make("profile.meta"))
                .component(TextInput::make("profile.secret").sensitive())
                .component(TextInput::make("archived.reason")),
            _ => Self::form(),
        }
    }

    fn record_value(record: &Value) -> Value {
        json!({
            "id": record["id"],
            "top_name": "显式覆写顶层",
            "archived": null,
            "profile": {
                "name": "显式覆写姓名",
                "empty_str": "",
                "null_val": null,
                "masked": "***",
                "meta": {"keep": 1}
            }
        })
    }
}

#[test]
fn edit_record_value_preserves_overrides_blanks_redactions_and_top_level_fields() {
    let raw = json!({
        "id": 9,
        "top_name": "原始顶层",
        "top_extra": "新增顶层",
        "archived": {"reason": "不应覆盖空父对象"},
        "profile": {
            "name": "原始姓名",
            "note": "仅编辑页新增",
            "empty_str": "原始非空",
            "null_val": "原始非空",
            "masked": "13800138000",
            "meta": {"keep": 1, "dropped": 2},
            "secret": "top-secret",
            "internal": "private"
        }
    });
    let edit = OverriddenEditMembers.edit_record_value(&raw);
    assert_eq!(edit["top_name"], json!("显式覆写顶层"));
    assert_eq!(edit["top_extra"], json!("新增顶层"));
    assert_eq!(edit["archived"], Value::Null);
    assert_eq!(edit["profile"]["name"], json!("显式覆写姓名"));
    assert_eq!(edit["profile"]["note"], json!("仅编辑页新增"));
    assert_eq!(edit["profile"]["empty_str"], json!(""));
    assert_eq!(edit["profile"]["null_val"], Value::Null);
    assert_eq!(edit["profile"]["masked"], json!("***"));
    assert_eq!(edit["profile"]["meta"], json!({"keep": 1}));
    assert!(edit["profile"].get("secret").is_none());
    assert!(edit["profile"].get("internal").is_none());
}

#[cfg(feature = "fly-sqlite")]
#[tokio::test]
async fn edit_page_save_preserves_untouched_edit_only_nested_sibling_across_four_samples() {
    use crate::LivecellRuntime;
    use crate::fly::resource::{ACTION_SAVE, EditPage, ResourceRoutes};
    use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct People<const BASE: bool> {
        db: DatabaseConnection,
        patch: bool,
        seen: Arc<Mutex<Vec<Value>>>,
    }

    impl<const BASE: bool> People<BASE> {
        async fn read(&self) -> Value {
            let row = self
                .db
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    "SELECT data FROM people WHERE id = 1",
                ))
                .await
                .unwrap()
                .unwrap();
            serde_json::from_str(&row.try_get::<String>("", "data").unwrap()).unwrap()
        }
    }

    fn with_note(schema: Schema) -> Schema {
        schema.component(TextInput::make("profile.note"))
    }

    impl<const BASE: bool> ResourceContract for People<BASE> {
        type Id = u64;
        type Record = Value;

        fn label() -> String {
            "People".to_owned()
        }

        fn routes() -> ResourceRoutes {
            ResourceRoutes::new("/people")
        }

        fn record_id(record: &Value) -> u64 {
            record["id"].as_u64().unwrap()
        }

        fn form() -> Schema {
            let schema = Schema::new().component(TextInput::make("profile.name"));
            if BASE { with_note(schema) } else { schema }
        }

        fn form_for(&self, scope: FormScope) -> Schema {
            match scope {
                FormScope::Edit if !BASE => with_note(Self::form()),
                _ => Self::form(),
            }
        }

        async fn access(
            &self,
            _: &Viewer,
            _: Option<&u64>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }

        async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
            Ok(self.read().await)
        }

        async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
            self.seen.lock().unwrap().push(data.clone());
            let mut row = self.read().await;
            if self.patch {
                for key in ["name", "note"] {
                    if let Some(value) = data["profile"].get(key) {
                        row["profile"][key] = value.clone();
                    }
                }
            } else {
                row["profile"] = data["profile"].clone();
            }
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    DbBackend::Sqlite,
                    "UPDATE people SET data = ? WHERE id = 1",
                    [row.to_string().into()],
                ))
                .await
                .unwrap();
            Ok(())
        }
    }

    async fn run_sample<const BASE: bool>(patch: bool, next_note: Option<&str>) {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_unprepared("CREATE TABLE people(id INTEGER PRIMARY KEY, data TEXT NOT NULL)")
            .await
            .unwrap();
        let seed = json!({"id": 1, "profile": {"name": "before", "note": "KEEP-73"}});
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO people VALUES(1, ?)",
            [seed.to_string().into()],
        ))
        .await
        .unwrap();
        let model = People::<BASE> {
            db,
            patch,
            seen: Default::default(),
        };
        let route = model.clone();
        let runtime = LivecellRuntime::default();
        runtime
            .page("/people/{id}/edit", move || EditPage::make(route.clone()))
            .unwrap();
        let mut page = runtime
            .test("/people/1/edit", Viewer::anonymous())
            .await
            .unwrap();
        assert!(
            page.html().contains("KEEP-73"),
            "base={BASE} patch={patch} next_note={next_note:?} 未回显 KEEP-73: {}",
            page.html()
        );
        assert!(page.html().contains("before"));
        page.set("field:profile.name", "after");
        if let Some(note) = next_note {
            page.set("field:profile.note", note);
        }
        page.submit(ACTION_SAVE).await.unwrap();
        page.assert_no_errors();
        let after = model.read().await;
        let seen = model.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(after["profile"]["name"], json!("after"));
        let expected_note = next_note.unwrap_or("KEEP-73");
        assert_eq!(
            after["profile"]["note"],
            json!(expected_note),
            "base={BASE} patch={patch} next_note={next_note:?} stored={after}"
        );
        if expected_note.is_empty() {
            assert!(
                !page.html().contains("KEEP-73"),
                "主动清空后页面仍残留 KEEP-73: {}",
                page.html()
            );
        } else {
            assert!(
                page.html().contains(expected_note),
                "保存后刷新未回显 {expected_note}: {}",
                page.html()
            );
        }
    }

    run_sample::<true>(false, None).await;
    run_sample::<false>(false, None).await;
    run_sample::<false>(true, None).await;
    run_sample::<false>(false, Some("changed")).await;
    run_sample::<false>(false, Some("")).await;
    run_sample::<false>(true, Some("")).await;
}
