//! `view_content` 激活主题页签下多张子表的实时流、Topic 广播与 `schema_state` 聚合。

use super::ViewContentState;
use crate::runtime::TopicMessage;
use crate::sdui::{EventCtx, LiveResult, StreamItem, StreamSpec, Viewer};
use serde_json::Value;

impl<O: Clone + Send + Sync + 'static> ViewContentState<O> {
    /// 聚合当前激活主题下全部已挂载子表的流，key 统一加 `rel:<slug>:` 前缀防碰撞。
    pub(crate) fn streams(&self) -> Vec<StreamSpec> {
        let mut out = Vec::new();
        for slug in self.active_relation_slugs() {
            let Some(child) = self.mounted.get(&slug) else {
                continue;
            };
            let prefix = format!("rel:{slug}:");
            for mut spec in child.streams() {
                if !spec.key.starts_with(&prefix) {
                    spec.key = format!("{prefix}{}", spec.key);
                }
                out.push(spec);
            }
        }
        out
    }

    /// 按 `rel:<slug>:` 前缀剥离并路由给对应已挂载子表；返回 `Ok(true)` 表示已按前缀接管。
    pub(crate) async fn on_stream(
        &mut self,
        item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<bool> {
        let Some(rest) = item.key().strip_prefix("rel:") else {
            return Ok(false);
        };
        let Some((slug, child_key)) = rest.split_once(':') else {
            return Ok(false);
        };
        let slug = slug.to_owned();
        let child_key = child_key.to_owned();
        let Some(child) = self.mounted.get_mut(&slug) else {
            ctx.skip_render();
            return Ok(true);
        };
        let (_, value) = item.into_parts();
        child
            .on_stream(StreamItem::new(child_key, value), ctx)
            .await?;
        if ctx.will_render_page()
            && let Some(owner) = self.owner.clone()
        {
            self.refresh_badges(&owner, ctx.viewer()).await;
        }
        Ok(true)
    }

    /// 广播 topic 消息给当前激活主题下全部已挂载子表，并按「任一子表要渲染即渲染」合并渲染标记。
    pub(crate) async fn info(
        &mut self,
        message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        let mut any_render = false;
        for slug in self.active_relation_slugs() {
            if let Some(child) = self.mounted.get_mut(&slug) {
                ctx.render_page();
                child.info(message, ctx).await?;
                any_render |= ctx.will_render_page();
            }
        }
        if any_render {
            ctx.render_page();
        } else {
            ctx.skip_render();
        }
        Ok(())
    }

    /// 合并当前激活主题下全部已挂载子表的 `schema_state`。
    pub(crate) fn schema_state(&self) -> Value {
        let mut merged = Value::Null;
        for slug in self.active_relation_slugs() {
            if let Some(child) = self.mounted.get(&slug) {
                merged = merge_schema_state(merged, child.schema_state());
            }
        }
        merged
    }

    /// 刷新 `view_content` 下全部已登记关联子表的动态角标计数。
    pub(crate) async fn refresh_all_badges(&mut self, owner: &O, viewer: &Viewer) {
        if !self.relations.is_empty() {
            self.refresh_badges(owner, viewer).await;
        }
    }
}

/// 递归合并两份 `schema_state` 对象；`Null` 视为空贡献，同名嵌套对象按键合并，其余由 `extra` 覆盖。
pub(crate) fn merge_schema_state(base: Value, extra: Value) -> Value {
    if extra.is_null() {
        return base;
    }
    if base.is_null() {
        return extra;
    }
    match (base, extra) {
        (Value::Object(mut left), Value::Object(right)) => {
            for (key, value) in right {
                let merged = match left.remove(&key) {
                    Some(existing) if existing.is_object() && value.is_object() => {
                        merge_schema_state(existing, value)
                    }
                    _ => value,
                };
                left.insert(key, merged);
            }
            Value::Object(left)
        }
        (_, other) => other,
    }
}
