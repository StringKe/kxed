use super::EventCtx;
use crate::{Effect, Html, StreamAt};

impl EventCtx<'_> {
    /// 在 `data-kxed-stream="{name}"` 容器里按 key 插入一项，同 key 已存在时原位替换。
    /// 列表项只在浏览器里，服务端不保留，整页重渲染也不会清掉已插入的项。
    pub fn stream_insert(
        &mut self,
        name: impl Into<String>,
        key: impl Into<String>,
        html: Html,
        at: StreamAt,
    ) {
        self.retained_assets.extend(html.assets());
        self.effects.push(Effect::StreamInsert {
            name: name.into(),
            key: key.into(),
            html: html.into_string(),
            at,
        });
    }

    pub fn stream_delete(&mut self, name: impl Into<String>, key: impl Into<String>) {
        self.effects.push(Effect::StreamDelete {
            name: name.into(),
            key: key.into(),
        });
    }
}
