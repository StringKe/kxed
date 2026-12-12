//! 独立消费 Fly、不带 kxed 宿主时，应用自己按名字实现 procedure：放行、校验与执行都在这里，按钮只写 `.run(RENAME)`。
//! 每次调用都带本页 viewer，记录按它的租户查找，查不到即不放行。

use crate::model;
use kxed_livecell::fly::sdui::{
    ComponentFuture, LiveError, LiveResult, LivecellRuntime, ProcedureInfo, ProcedureKind,
    ProcedureRunner, Viewer,
};
use kxed_livecell::fly::seaorm::SeaOrmStore;
use serde_json::{json, Value};
use std::any::Any;
use std::sync::Arc;

pub const RENAME: &str = "notes.rename";

pub struct NoteProcedures(pub SeaOrmStore<model::Entity>);

pub fn install(runtime: &LivecellRuntime, store: &SeaOrmStore<model::Entity>) {
    assert!(runtime.set_procedure_runner(Arc::new(NoteProcedures(store.clone()))));
}

impl NoteProcedures {
    async fn visible(&self, viewer: &Viewer, id: &Value) -> LiveResult<Option<i64>> {
        let Some(id) = id
            .as_i64()
            .or_else(|| id.as_str().and_then(|text| text.parse().ok()))
        else {
            return Ok(None);
        };
        let found = self
            .0
            .find(viewer, id)
            .await
            .map_err(|error| LiveError::unavailable(error.to_string()))?;
        Ok(found.map(|_| id))
    }

    fn title(input: &Value) -> LiveResult<String> {
        let title = input["title"].as_str().map(str::trim).unwrap_or_default();
        if title.is_empty() {
            let fields = [("title".to_owned(), vec!["Title is required".to_owned()])].into();
            return Err(LiveError::invalid("Check the highlighted fields.").with_fields(fields));
        }
        Ok(title.to_owned())
    }
}

impl ProcedureRunner for NoteProcedures {
    fn call<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            if name != RENAME || !viewer.is_authenticated() {
                return Err(LiveError::not_found(format!("no procedure `{name}`")));
            }
            let title = Self::title(&input)?;
            let id = self
                .visible(viewer, &input["id"])
                .await?
                .ok_or_else(|| LiveError::not_found("no such note"))?;
            self.0
                .update(viewer, id, &json!({ "title": title }))
                .await
                .map_err(|error| LiveError::unavailable(error.to_string()))?;
            Ok(Value::Null)
        })
    }

    fn admit_many<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move {
            let mut admitted = Vec::with_capacity(keys.len());
            for key in &keys {
                admitted.push(
                    name == RENAME
                        && viewer.is_authenticated()
                        && self.visible(viewer, key).await?.is_some(),
                );
            }
            Ok(admitted)
        })
    }

    fn validate<'a>(
        &'a self,
        _: &'a Viewer,
        _: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async move { Self::title(&input).map(drop) })
    }

    fn describe(&self, name: &str) -> Option<ProcedureInfo> {
        (name == RENAME).then(|| ProcedureInfo::new(ProcedureKind::Mutation, false, true))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
