//! 详情页 `view_content` 运行时状态：管理激活主题、同主题内多张子表懒加载、事件路由、URL 同步与父子变更联动刷新。

use super::query::{resolve_active_tab, target_matches_relation};
use super::{
    ACTION_SELECT_VIEW_TAB, ACTION_SYNC_EMBEDDED_QUERY, ViewBlock, ViewContent, with_view_tab_query,
};
use crate::fly::resource::{ACTION_REFRESH_RELATION, EmbeddedRelation};
use crate::sdui::{
    ComponentBox, ComponentEvent, ComponentOperation, EventCtx, Language, LiveResult, MountCtx,
    Style, Viewer,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// `ViewPage` 持有的 `view_content` 运行时宿主。
pub(crate) struct ViewContentState<O> {
    pub(super) content: Option<ViewContent>,
    pub(super) relations: BTreeMap<String, EmbeddedRelation<O>>,
    pub(super) active: usize,
    pub(super) mounted: BTreeMap<String, ComponentBox>,
    pub(super) badges: BTreeMap<String, Option<usize>>,
    pub(super) path: String,
    pub(super) query: Option<String>,
    pub(super) owner: Option<O>,
    pub(super) language: Language,
}

impl<O> Default for ViewContentState<O> {
    fn default() -> Self {
        Self {
            content: None,
            relations: BTreeMap::new(),
            active: 0,
            mounted: BTreeMap::new(),
            badges: BTreeMap::new(),
            path: String::new(),
            query: None,
            owner: None,
            language: Language::default(),
        }
    }
}

impl<O: Clone + Send + Sync + 'static> ViewContentState<O> {
    pub(crate) fn is_active(&self) -> bool {
        self.content.as_ref().is_some_and(|c| !c.is_empty())
    }

    pub(crate) fn active_slug(&self) -> Option<&str> {
        self.content
            .as_ref()?
            .tabs()
            .get(self.active)
            .map(|tab| tab.slug())
    }

    pub(crate) fn clear(&mut self) {
        self.content = None;
        self.relations.clear();
        self.mounted.clear();
        self.badges.clear();
        self.owner = None;
        self.active = 0;
    }

    pub(crate) fn owns_event(&self, event: &ComponentEvent) -> bool {
        if !self.is_active() {
            return false;
        }
        if event.target == ACTION_SELECT_VIEW_TAB {
            return true;
        }
        self.target_relation_slug(&event.target).is_some()
    }

    pub(crate) async fn mount(
        &mut self,
        content: ViewContent,
        relations: &[EmbeddedRelation<O>],
        owner: O,
        ctx: &mut MountCtx<'_>,
    ) -> LiveResult {
        let reg_slugs: Vec<&str> = relations.iter().map(EmbeddedRelation::slug).collect();
        let validation = content.validate_relations(&reg_slugs);
        if !validation.missing.is_empty() || !validation.duplicate.is_empty() {
            tracing::warn!(
                target: "kxed::livecell",
                missing = ?validation.missing,
                duplicate = ?validation.duplicate,
                "view_content references missing or duplicate embedded relations"
            );
        }

        self.relations = relations
            .iter()
            .cloned()
            .map(|rel| (rel.slug().to_owned(), rel))
            .collect();
        self.path = ctx.path().to_string();
        self.query = ctx.query().map(str::to_string);
        self.language = ctx.language();
        self.owner = Some(owner.clone());
        self.active = resolve_active_tab(&content, self.query.as_deref());
        self.content = Some(content);
        self.mounted.clear();

        self.refresh_badges(&owner, ctx.viewer()).await;
        self.mount_active_tab_relations(&owner, ctx).await
    }

    /// 路由主题切换或单张子表事件；返回 `Ok(Some(mutates_parent))` 表示已消费，未命中返回 `Ok(None)`。
    pub(crate) async fn dispatch_event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<Option<bool>> {
        if !self.is_active() || self.owner.is_none() {
            return Ok(None);
        }
        if event.target == ACTION_SELECT_VIEW_TAB {
            if let ComponentOperation::Call { params, .. } = &event.operation
                && let Some(slug) = params.first().and_then(Value::as_str)
                && self.select_tab(slug, ctx)
            {
                return Ok(Some(false));
            }
            return Ok(None);
        }
        let Some(slug) = self.target_relation_slug(&event.target) else {
            return Ok(None);
        };
        let mutates =
            event.target.starts_with("fly_action:") || event.target.starts_with("fly_delete:");
        let is_dismiss = event.target.starts_with("fly_dismiss_feedback:");
        let Some(child) = self.mounted.get_mut(&slug) else {
            return Ok(None);
        };
        child.event(event, ctx).await?;
        if let Some(nav_url) = ctx.pending_navigation_url().map(str::to_owned)
            && let Some((_, next_query)) = nav_url.split_once('?')
        {
            self.query = Some(next_query.to_owned());
            self.sync_sibling_queries(&slug, next_query, ctx).await?;
        }
        if let Some(owner) = self.owner.clone() {
            if mutates {
                self.refresh_badges(&owner, ctx.viewer()).await;
            } else if !is_dismiss {
                self.refresh_single_badge(&slug, &owner, ctx.viewer()).await;
            }
        }
        Ok(Some(mutates))
    }

    /// 父记录发生变更后刷新 `view_content` 摘要、角标计数并重载当前可见主题下的全部子表。
    pub(crate) async fn refresh_after_parent_mutation(
        &mut self,
        updated: Option<ViewContent>,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if !self.is_active() {
            return Ok(());
        }
        if let Some(next) = updated.filter(|c| !c.is_empty()) {
            let max = next.tabs().len().saturating_sub(1);
            self.active = self.active.min(max);
            self.content = Some(next);
        }
        let Some(owner) = self.owner.clone() else {
            return Ok(());
        };
        self.refresh_badges(&owner, ctx.viewer()).await;
        let active_slugs = self.active_relation_slugs();
        self.mounted.retain(|slug, _| active_slugs.contains(slug));
        for slug in active_slugs {
            if let Some(child) = self.mounted.get_mut(&slug) {
                let refresh_event = ComponentEvent {
                    target: ACTION_REFRESH_RELATION.to_owned(),
                    payload: Value::Null,
                    operation: ComponentOperation::Call {
                        params: Vec::new(),
                        metadata: Value::Null,
                    },
                };
                child.event(refresh_event, ctx).await?;
            }
        }
        Ok(())
    }

    /// 仅更新 `view_content` 中的静态摘要内容（例如子表写操作导致父记录重读后同步更新资金摘要）。
    pub(crate) fn update_content(&mut self, updated: Option<ViewContent>) {
        if let Some(next) = updated.filter(|c| !c.is_empty()) {
            let max = next.tabs().len().saturating_sub(1);
            self.active = self.active.min(max);
            self.content = Some(next);
        }
    }

    pub(crate) fn styles(&self) -> Vec<Style> {
        let mut styles = Vec::new();
        for slug in self.active_relation_slugs() {
            if let Some(child) = self.mounted.get(&slug) {
                styles.extend(child.styles());
            }
        }
        styles
    }

    fn select_tab(&mut self, slug: &str, ctx: &mut EventCtx<'_>) -> bool {
        let Some(content) = &self.content else {
            return false;
        };
        let Some(index) = content.tabs().iter().position(|tab| tab.slug() == slug) else {
            return false;
        };
        self.active = index;
        let (url, query) = with_view_tab_query(&self.path, self.query.as_deref(), slug);
        self.query = Some(query);
        ctx.navigate(url);
        true
    }

    async fn mount_active_tab_relations(
        &mut self,
        owner: &O,
        ctx: &mut MountCtx<'_>,
    ) -> LiveResult {
        let Some(tab_slug) = self.active_slug().map(str::to_owned) else {
            return Ok(());
        };
        let slugs = self.active_relation_slugs();
        for slug in slugs {
            if self.mounted.contains_key(&slug) {
                continue;
            }
            let Some(relation) = self.relations.get(&slug) else {
                continue;
            };
            let mut child = relation.build_in_view_tab(owner.clone(), tab_slug.clone());
            child.mount(ctx).await?;
            self.mounted.insert(slug, child);
        }
        Ok(())
    }

    pub(super) fn active_relation_slugs(&self) -> Vec<String> {
        let Some(tab) = self
            .content
            .as_ref()
            .and_then(|c| c.tabs().get(self.active))
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for block in tab.blocks() {
            if let ViewBlock::Relation(slug) = block
                && !out.contains(slug)
            {
                out.push(slug.clone());
            }
        }
        out
    }

    fn target_relation_slug(&self, target: &str) -> Option<String> {
        self.mounted
            .keys()
            .find(|slug| target_matches_relation(target, slug))
            .cloned()
    }

    async fn sync_sibling_queries(
        &mut self,
        source_slug: &str,
        next_query: &str,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        let siblings: Vec<String> = self
            .mounted
            .keys()
            .filter(|slug| slug.as_str() != source_slug)
            .cloned()
            .collect();
        for sibling in siblings {
            if let Some(child) = self.mounted.get_mut(&sibling) {
                let sync_event = ComponentEvent {
                    target: ACTION_SYNC_EMBEDDED_QUERY.to_owned(),
                    payload: Value::Null,
                    operation: ComponentOperation::Call {
                        params: vec![json!(next_query)],
                        metadata: Value::Null,
                    },
                };
                child.event(sync_event, ctx).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn refresh_badges(&mut self, owner: &O, viewer: &Viewer) {
        let entries: Vec<(String, EmbeddedRelation<O>)> = self
            .relations
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let resolved = futures_util::future::join_all(
            entries
                .iter()
                .map(|(_, rel)| rel.resolve_badge(owner, viewer)),
        )
        .await;
        self.badges = entries
            .into_iter()
            .map(|(slug, _)| slug)
            .zip(resolved)
            .collect();
    }

    async fn refresh_single_badge(&mut self, slug: &str, owner: &O, viewer: &Viewer) {
        if let Some(rel) = self.relations.get(slug).filter(|r| r.has_dynamic_badge()) {
            let value = rel.resolve_badge(owner, viewer).await;
            self.badges.insert(slug.to_owned(), value);
        }
    }
}
