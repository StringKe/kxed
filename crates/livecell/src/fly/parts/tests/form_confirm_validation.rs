//! 保存确认与校验的先后：没过校验不出确认也不写入，过了才出确认，点确认时再校验一次。

use crate::LiveTest;
use crate::fly::{
    ACTION_SAVE, ACTION_SAVE_CONFIRM, CreatePage, EditPage, FormConfirm, FormScope, ResourceAccess,
    ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::{LivecellRuntime, Rule, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const PROMPT: &str = "现在发布？";
const BUSINESS_ERROR: &str = "标题已被占用";

#[derive(Clone, Default)]
struct Articles {
    /// 打开后标题最多 3 个字，模拟确认开着时规则变严。
    strict: Arc<AtomicBool>,
    asked: Arc<AtomicUsize>,
    writes: Arc<Mutex<Vec<Value>>>,
}

impl Articles {
    fn ask(&self, data: &Value) -> Result<Option<FormConfirm>, ResourceError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if data["title"] == "taken" {
            return Err(ResourceError::validation("title", BUSINESS_ERROR));
        }
        Ok(Some(FormConfirm::new(PROMPT).confirm_label("发布")))
    }

    fn writes(&self) -> usize {
        self.writes.lock().unwrap().len()
    }
}

impl ResourceContract for Articles {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Article".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title").required())
    }

    fn form_for(&self, _: FormScope) -> Schema {
        let title = TextInput::make("title").required();
        let title = if self.strict.load(Ordering::SeqCst) {
            title.rule(Rule::max_length(3))
        } else {
            title
        };
        Schema::new().component(title)
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "title": "first"}))
    }

    async fn confirm_create(
        &self,
        _: &Viewer,
        data: &Value,
    ) -> Result<Option<FormConfirm>, ResourceError> {
        self.ask(data)
    }

    async fn confirm_update(
        &self,
        _: &Viewer,
        _: &u64,
        _: &Value,
        data: &Value,
    ) -> Result<Option<FormConfirm>, ResourceError> {
        self.ask(data)
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        self.writes.lock().unwrap().push(data.clone());
        Ok(1)
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        self.writes.lock().unwrap().push(data.clone());
        Ok(())
    }
}

fn runtime(articles: &Articles) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let (create, edit) = (articles.clone(), articles.clone());
    runtime
        .page("/articles/create", move || {
            CreatePage::with_routes(create.clone(), ResourceRoutes::new("articles"))
        })
        .unwrap();
    runtime
        .page("/articles/{id}/edit", move || {
            EditPage::with_routes(edit.clone(), ResourceRoutes::new("articles"))
        })
        .unwrap();
    runtime
}

async fn save(page: &mut LiveTest<'_>, title: &str) {
    page.set("field:title", title).sync().await.unwrap();
    page.call(ACTION_SAVE, []).await.unwrap();
}

fn assert_rejected(page: &LiveTest<'_>, articles: &Articles, case: &str) {
    assert!(!page.html().contains(PROMPT), "{case}: {}", page.html());
    assert!(
        page.html().contains("aria-invalid=\"true\""),
        "{case}: {}",
        page.html()
    );
    assert_eq!(articles.writes(), 0, "{case}");
}

const PATHS: [&str; 2] = ["/articles/create", "/articles/1/edit"];

#[tokio::test]
async fn a_form_that_fails_validation_is_marked_without_asking_or_writing() {
    for path in PATHS {
        let articles = Articles::default();
        let runtime = runtime(&articles);
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        save(&mut page, "").await;
        assert_rejected(&page, &articles, path);
        assert_eq!(articles.asked.load(Ordering::SeqCst), 0, "{path}");

        // 字段规则写不出来的业务校验放在确认钩子里，同样只标红，不出确认。
        save(&mut page, "taken").await;
        assert_rejected(&page, &articles, path);
        assert!(page.html().contains(BUSINESS_ERROR), "{path}");
    }
}

#[tokio::test]
async fn a_valid_form_asks_first_and_writes_only_after_the_confirm() {
    for path in PATHS {
        let articles = Articles::default();
        let runtime = runtime(&articles);
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        save(&mut page, "launch").await;
        assert!(page.html().contains(PROMPT), "{path}: {}", page.html());
        assert_eq!(articles.writes(), 0, "{path}");

        page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
        assert_eq!(articles.writes(), 1, "{path}");
        assert_eq!(articles.writes.lock().unwrap()[0]["title"], "launch");
    }
}

#[tokio::test]
async fn confirming_validates_again_before_writing() {
    for path in PATHS {
        let articles = Articles::default();
        let runtime = runtime(&articles);
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        save(&mut page, "launch").await;
        assert!(page.html().contains(PROMPT), "{path}: {}", page.html());

        articles.strict.store(true, Ordering::SeqCst);
        page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
        assert_rejected(&page, &articles, path);
    }
}
