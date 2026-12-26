//! 滚动升级旧客户端 `BeforeAlpine` 脚本兼容与缺失提示回退。

use super::delivery::merged_descriptors;
use super::{MountedPage, PageState, RuntimeInner};
use crate::{AssetDescriptor, Assets, Effect};
use std::collections::BTreeSet;

pub(super) fn before_alpine_script_stem(descriptor: &AssetDescriptor) -> Option<String> {
    let AssetDescriptor::Script {
        order: crate::ScriptOrder::BeforeAlpine,
        key,
        ..
    } = descriptor
    else {
        return None;
    };
    Some(match key.rsplit_once(':') {
        Some((prefix, hash)) if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            prefix.to_owned()
        }
        _ => key.clone(),
    })
}

pub(super) fn before_alpine_script_stems(descriptors: &[AssetDescriptor]) -> BTreeSet<String> {
    descriptors
        .iter()
        .filter_map(before_alpine_script_stem)
        .collect()
}

pub(super) fn has_before_alpine_scripts(assets: &Assets, views: &[&kxed_view::Assets]) -> bool {
    merged_descriptors(assets, views)
        .iter()
        .any(|d| before_alpine_script_stem(d).is_some())
}

/// 动态响应的资产清单：未声明新能力的旧浏览器在 Alpine 启动后无法安装新 hash 的 `before_alpine` 脚本。
pub(super) fn response_descriptors(
    assets: &Assets,
    views: &[&kxed_view::Assets],
    supports_region_patch: bool,
) -> Vec<AssetDescriptor> {
    let mut descriptors = merged_descriptors(assets, views);
    if !supports_region_patch {
        descriptors.retain(|descriptor| before_alpine_script_stem(descriptor).is_none());
    }
    descriptors
}

/// 重挂响应资产与效果：旧客户端 `revision == 0` 且回放引入了首屏未加载的新 `BeforeAlpine` 脚本时，退回基线页并给出可见刷新提示。
pub(super) fn finalize_remount_assets(
    inner: &RuntimeInner,
    old_page: &str,
    mounted: &MountedPage,
    state: &mut PageState,
    revision: u64,
    rendered_html: String,
    view_assets: &kxed_view::Assets,
) -> (Vec<AssetDescriptor>, Vec<Effect>) {
    let mut descriptors = merged_descriptors(&mounted.assets, &[view_assets]);
    if !state.supports_region_patch {
        let missing = revision == 0
            && descriptors
                .iter()
                .filter_map(before_alpine_script_stem)
                .any(|stem| !state.loaded_before_alpine_scripts.contains(&stem));
        descriptors.retain(|descriptor| before_alpine_script_stem(descriptor).is_none());
        if missing {
            state.last_html = Some(mounted.html.clone());
            let mut effects = vec![Effect::Morph {
                target: old_page.to_owned(),
                html: mounted.html.clone(),
            }];
            if let Ok(Some(notice)) = inner.record_notifications(
                &state.session,
                &mounted.page,
                vec![legacy_missing_script_notice(&state.locale)],
            ) {
                effects.push(notice.effect);
            }
            return (descriptors, effects);
        }
    }
    state
        .loaded_before_alpine_scripts
        .extend(before_alpine_script_stems(&descriptors));
    (
        descriptors,
        vec![Effect::Morph {
            target: old_page.to_owned(),
            html: rendered_html,
        }],
    )
}

/// 事件响应资产清单：旧客户端若遇到页面/组件自身引入的未加载 `BeforeAlpine` 脚本，不替换页面 DOM（保护半填内容），改通过通知区展示可见刷新提示。
/// 通知区单独带入的脚本（如 toast 倒计时脚本）仅在旧客户端响应资产中过滤，不因此丢弃页面本体更新。
pub(super) fn finalize_event_assets(
    inner: &RuntimeInner,
    page: &str,
    state: &mut PageState,
    assets: &Assets,
    views: &[&kxed_view::Assets],
    notification_assets: Option<(&Assets, &kxed_view::Assets)>,
    effects: &mut Vec<Effect>,
) -> Vec<AssetDescriptor> {
    let page_descriptors = merged_descriptors(assets, views);
    let mut descriptors = match notification_assets {
        Some((notif_assets, notif_view_assets)) => {
            let mut combined_assets = assets.clone();
            combined_assets.extend(notif_assets);
            let mut combined_views = Vec::with_capacity(views.len() + 1);
            combined_views.extend_from_slice(views);
            combined_views.push(notif_view_assets);
            merged_descriptors(&combined_assets, &combined_views)
        }
        None => page_descriptors.clone(),
    };
    if !state.supports_region_patch {
        let missing = page_descriptors
            .iter()
            .filter_map(before_alpine_script_stem)
            .any(|stem| !state.loaded_before_alpine_scripts.contains(&stem));
        descriptors.retain(|descriptor| before_alpine_script_stem(descriptor).is_none());
        if missing {
            apply_legacy_script_fallback(inner, &state.session, page, &state.locale, effects);
            state.last_html = None;
        }
        return descriptors;
    }
    state
        .loaded_before_alpine_scripts
        .extend(before_alpine_script_stems(&descriptors));
    descriptors
}

fn legacy_missing_script_notice(locale: &crate::Locale) -> crate::live::NotificationDraft {
    let message = if locale.as_str().starts_with("zh") {
        "页面版本已更新，当前功能需要新版脚本。您填写的内容仍保留在页面上，请刷新页面后继续。"
    } else {
        "Page updated. This feature requires updated scripts. Your current input is still on the page; reload the page to continue."
    };
    crate::live::NotificationDraft {
        level: "warning".to_owned(),
        message: message.to_owned(),
    }
}

fn apply_legacy_script_fallback(
    inner: &RuntimeInner,
    session: &str,
    page: &str,
    locale: &crate::Locale,
    effects: &mut Vec<Effect>,
) {
    let notice = inner
        .record_notifications(session, page, vec![legacy_missing_script_notice(locale)])
        .ok()
        .flatten();
    effects.retain(|effect| match effect {
        Effect::Morph { target, .. } | Effect::Patch { target, .. } => {
            target != page && target != "livecell-notifications"
        }
        Effect::Append { target, .. } => target != page,
        Effect::StreamInsert { .. } | Effect::StreamDelete { .. } => false,
        _ => true,
    });
    if let Some(delivery) = notice {
        effects.push(delivery.effect);
    }
}
