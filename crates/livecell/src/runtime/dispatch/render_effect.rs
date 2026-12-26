//! 事件渲染与增量 Patch 帧组装：优先走显式 `BlockSnapshot` Diff，其次走自动锚点 Diff，拦截空 `FullSync` 并在结构变更时平滑回退 `Effect::Morph`。

use crate::runtime::{LivecellRuntime, PageState, render_page};
use crate::{AssetCollector, Effect, JsonPatchFrame, PatchOp, RenderCtx, Viewer};
use std::collections::BTreeMap;

impl LivecellRuntime {
    pub(super) fn render_event_page_effect(
        &self,
        page: &str,
        state: &mut PageState,
        viewer: &Viewer,
        validation_errors: &BTreeMap<String, Vec<String>>,
        assets: &crate::Assets,
        view_assets: &mut AssetCollector,
    ) -> Option<Effect> {
        let render_started = std::time::Instant::now();
        let mut known_sensitive = std::mem::take(&mut state.sensitive);
        let mut collections = Default::default();
        let language = self.inner.language(state.locale.clone());
        let rendered = render_page(
            &state.component,
            &mut state.reactive,
            RenderCtx::with_validation(page, state.revision, validation_errors),
            viewer,
            crate::RenderOperation::Event,
            &state.field_store,
            crate::runtime::page_render::Snapshot {
                restore: self.inner.is_recovery_enabled(),
                max_store_bytes: self.inner.max_store_bytes(),
                known_sensitive: &mut known_sensitive,
                collections: &mut collections,
                long: &mut state.long,
                language: &language,
                push_transport: state.push_transport,
                #[cfg(feature = "sdui")]
                rich_text: self.rich_text_settings(),
            },
        );
        let render_us = crate::runtime::trace::elapsed_us(render_started);
        crate::runtime::trace::record_event_render(
            page,
            state.revision,
            rendered.html.len(),
            render_us,
        );
        state.sensitive = known_sensitive;
        if !collections.is_empty() || !state.collections.is_empty() {
            state.collections = std::sync::Arc::new(collections);
        }
        view_assets.extend_assets(&rendered.view_assets);

        let resync = std::mem::take(&mut state.resync_fields);
        if let Some(next_snap) = rendered.snapshot {
            if !resync && state.has_valid_snapshot_baseline() {
                state.block_arena.begin_frame();
                let idx = state.block_arena.push_current(next_snap);
                if let (Some(prev), Some(curr)) = (
                    state.block_arena.previous(idx),
                    state.block_arena.current(idx),
                ) {
                    let mut ops = crate::diff_blocks(prev, curr, &mut state.diff_scratch);
                    if ops.iter().any(|op| matches!(op, PatchOp::FullSync { .. })) {
                        if rendered.html.is_empty() {
                            return Some(fallback_morph(page, state, rendered.html, true));
                        }
                        ops = vec![PatchOp::FullSync {
                            html: rendered.html.clone(),
                        }];
                    }
                    if crate::runtime::outbound::validate_patch_ops(&ops, &self.inner.config)
                        .is_ok()
                    {
                        return Some(commit_patch_frame(
                            page,
                            state,
                            ops,
                            rendered.html,
                            assets,
                            &rendered.view_assets,
                            true,
                        ));
                    }
                }
                return Some(fallback_morph(page, state, rendered.html, true));
            }
            let effect = fallback_morph(page, state, rendered.html, false);
            state.record_snapshot_baseline(next_snap);
            return Some(effect);
        }

        state.invalidate_snapshot_baseline();
        if !resync && let Some(prev) = state.last_html.as_deref() {
            // 零变化短路：画面字节完全一致时不回发任何界面 Effect。
            if prev == rendered.html {
                return None;
            }
            if let Some(ops) = crate::runtime::page_render::diff_auto_slots(prev, &rendered.html)
                .or_else(|| {
                    state
                        .supports_region_patch
                        .then(|| {
                            crate::runtime::page_render::diff_html_regions(prev, &rendered.html)
                        })
                        .flatten()
                })
                .filter(|ops| {
                    crate::runtime::outbound::validate_patch_ops(ops, &self.inner.config).is_ok()
                })
            {
                if ops.is_empty() {
                    return None;
                }
                return Some(commit_patch_frame(
                    page,
                    state,
                    ops,
                    rendered.html,
                    assets,
                    &rendered.view_assets,
                    false,
                ));
            }
        }

        Some(fallback_morph(page, state, rendered.html, false))
    }
}

fn commit_patch_frame(
    page: &str,
    state: &mut PageState,
    ops: Vec<PatchOp>,
    html: String,
    assets: &crate::Assets,
    view_assets: &kxed_view::Assets,
    keep_snapshot_baseline: bool,
) -> Effect {
    let epoch = state.advance_render_epoch();
    if keep_snapshot_baseline {
        state.snapshot_epoch = Some(epoch);
    } else {
        state.invalidate_snapshot_baseline();
    }
    let base_seq = state.patch_seq;
    let next_seq = base_seq.wrapping_add(1);
    state.patch_seq = next_seq;
    let frame = JsonPatchFrame {
        base_seq,
        next_seq,
        templates: Vec::new(),
        ops,
    };
    crate::runtime::trace::record_diff_patch(frame.ops.len(), html.len(), next_seq.into(), 0);
    let descriptors = crate::runtime::delivery::merged_descriptors(assets, &[view_assets]);
    state.patch_history.push(frame.clone(), descriptors);
    state.last_html = Some(html);
    Effect::Patch {
        target: page.to_owned(),
        frame,
    }
}

fn fallback_morph(
    page: &str,
    state: &mut PageState,
    html: String,
    keep_snapshot_baseline: bool,
) -> Effect {
    crate::runtime::trace::record_diff_morph(html.len(), 0);
    let epoch = state.advance_render_epoch();
    if keep_snapshot_baseline {
        state.snapshot_epoch = Some(epoch);
    } else {
        state.invalidate_snapshot_baseline();
    }
    state.last_morph_patch_seq = Some(state.patch_seq);
    state.patch_history.reset_evicted(state.patch_seq);
    state.last_html = Some(html.clone());
    Effect::Morph {
        target: page.to_owned(),
        html,
    }
}
