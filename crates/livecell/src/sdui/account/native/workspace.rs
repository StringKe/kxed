//! 工作区布局：顶栏（品牌与返回入口）、左侧分组导航、右侧一组卡片。带标题的表单各占一张卡片，同组的后续表单（逐个租户的切换按钮）并进上一张卡片。

use super::hooks::{self, AccountHookView};
use super::page::{AccountBlock, AccountNavItem};
use crate::hooks::AccountHook;
use crate::sdui::{icons, RenderSink, RenderSsr};

pub(super) struct Parts<'a> {
    pub title: &'a str,
    pub subheading: Option<&'a str>,
    pub brand: Option<&'a (dyn RenderSsr + Send + Sync)>,
    pub brand_title: Option<&'a str>,
    pub nav: Option<&'a [AccountNavItem]>,
    pub back: (&'a str, &'a str),
    pub feedback: Option<&'a (String, bool)>,
}

struct CardGroup<'a> {
    label: Option<&'a str>,
    items: Vec<(usize, &'a AccountBlock)>,
}

fn partition_blocks(blocks: &[AccountBlock]) -> (Vec<&AccountBlock>, Vec<CardGroup<'_>>) {
    let mut lead = Vec::new();
    let mut cards: Vec<CardGroup<'_>> = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        match block {
            AccountBlock::Form(form) => {
                let label = form.heading.as_deref();
                let continued = form.continues;
                match cards.last_mut() {
                    Some(card) if continued => card.items.push((index, block)),
                    _ => cards.push(CardGroup {
                        label,
                        items: vec![(index, block)],
                    }),
                }
            }
            AccountBlock::Card(label, _) => cards.push(CardGroup {
                label: Some(label.as_str()),
                items: vec![(index, block)],
            }),
            AccountBlock::Content(_) => match cards.last_mut() {
                Some(card) => card.items.push((index, block)),
                None => lead.push(block),
            },
        }
    }
    (lead, cards)
}

fn render_block(
    index: usize,
    block: &AccountBlock,
    csrf: &str,
    lang: &str,
    hook_view: Option<AccountHookView<'_>>,
    sink: &mut RenderSink<'_>,
) {
    match block {
        AccountBlock::Form(form) => form.render_to(csrf, index, lang, hook_view, sink),
        AccountBlock::Card(_, view) | AccountBlock::Content(view) => view.render_to(sink),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_cards(
    subheading: Option<&str>,
    feedback: Option<&(String, bool)>,
    blocks: &[AccountBlock],
    after_cards: &[Box<dyn RenderSsr + Send + Sync>],
    csrf: &str,
    lang: &str,
    hook_view: Option<AccountHookView<'_>>,
    sink: &mut RenderSink<'_>,
) {
    let (lead, cards) = partition_blocks(blocks);
    sink.buf.push_static("<div class=\"kxed-account-content\">");
    hooks::render_slot(hook_view, AccountHook::PageBefore, sink);
    if let Some(subheading) = subheading {
        sink.buf.push_static("<p class=\"kxed-account-note\">");
        sink.buf.push_escaped(subheading);
        sink.buf.push_static("</p>");
    }
    hooks::render_feedback(feedback, sink);
    for block in lead {
        render_block(0, block, csrf, lang, hook_view, sink);
    }
    if !cards.is_empty() {
        sink.buf.push_static("<div class=\"kxed-account-cards\">");
        for (card_index, card) in cards.iter().enumerate() {
            sink.buf
                .push_static("<section class=\"kxed-account-card\" id=\"");
            sink.buf.push_attr_escaped(&card_id(card_index));
            sink.buf.push_static("\">");
            for &(block_index, block) in &card.items {
                render_block(block_index, block, csrf, lang, hook_view, sink);
            }
            sink.buf.push_static("</section>");
        }
        sink.buf.push_static("</div>");
    }
    for view in after_cards {
        view.render_to(sink);
    }
    hooks::render_slot(hook_view, AccountHook::PageAfter, sink);
    sink.buf.push_static("</div>");
}

pub(super) fn render(
    parts: Parts<'_>,
    blocks: &[AccountBlock],
    after_cards: &[Box<dyn RenderSsr + Send + Sync>],
    csrf: &str,
    lang: &str,
    hook_view: Option<AccountHookView<'_>>,
    sink: &mut RenderSink<'_>,
) {
    let (lead, cards) = partition_blocks(blocks);
    let (href, label) = parts.back;

    sink.buf
        .push_static("<div class=\"kxed-account-workspace\"><header class=\"kxed-account-bar\"><div class=\"kxed-account-bar-inner\"><div class=\"kxed-account-brand\">");
    if let Some(brand) = parts.brand {
        brand.render_to(sink);
    } else {
        let heading = parts.brand_title.unwrap_or(parts.title);
        sink.buf
            .push_static("<span class=\"kxed-account-brand-fallback\"><span class=\"kxed-account-brand-mark\" aria-hidden=\"true\">");
        icons::user().render_to(sink);
        sink.buf
            .push_static("</span><span class=\"kxed-account-brand-title\">");
        sink.buf.push_escaped(heading);
        sink.buf.push_static("</span></span>");
    }
    sink.buf
        .push_static("</div><a class=\"kxed-button kxed-color-default kxed-account-back\" href=\"");
    sink.buf.push_attr_escaped(href);
    sink.buf.push_static("\">");
    sink.buf.push_escaped(label);
    sink.buf
        .push_static("</a></div></header><div class=\"kxed-account-shell\"><div class=\"kxed-account-intro\">");

    hooks::render_slot(hook_view, AccountHook::PageBefore, sink);
    sink.buf.push_static("<h1 class=\"kxed-account-title\">");
    sink.buf.push_escaped(parts.title);
    sink.buf.push_static("</h1>");
    if let Some(subheading) = parts.subheading {
        sink.buf.push_static("<p class=\"kxed-account-note\">");
        sink.buf.push_escaped(subheading);
        sink.buf.push_static("</p>");
    }
    hooks::render_feedback(parts.feedback, sink);
    for block in lead {
        render_block(0, block, csrf, lang, hook_view, sink);
    }
    sink.buf.push_static("</div>");

    hooks::render_slot(hook_view, AccountHook::WorkspaceNavBefore, sink);
    sink.buf
        .push_static("<nav class=\"kxed-account-nav\" aria-label=\"");
    sink.buf.push_attr_escaped(parts.title);
    sink.buf.push_static("\">");
    match parts.nav {
        Some(items) => {
            for item in items {
                if item.divider_before {
                    sink.buf
                        .push_static("<span class=\"kxed-account-nav-divider\" aria-hidden=\"true\"></span>");
                }
                sink.buf.push_static("<a class=\"kxed-account-nav-link\"");
                if item.current {
                    sink.buf.push_static(" aria-current=\"page\"");
                }
                sink.buf.push_static(" href=\"");
                sink.buf.push_attr_escaped(&item.href);
                sink.buf.push_static("\">");
                sink.buf.push_escaped(&item.label);
                sink.buf.push_static("</a>");
            }
        }
        None => {
            for (index, card) in cards.iter().enumerate() {
                if let Some(card_label) = card.label {
                    sink.buf
                        .push_static("<a class=\"kxed-account-nav-link\" href=\"#");
                    sink.buf.push_attr_escaped(&card_id(index));
                    sink.buf.push_static("\">");
                    sink.buf.push_escaped(card_label);
                    sink.buf.push_static("</a>");
                }
            }
        }
    }
    sink.buf.push_static("</nav>");
    hooks::render_slot(hook_view, AccountHook::WorkspaceNavAfter, sink);

    sink.buf.push_static("<div class=\"kxed-account-cards\">");
    for (card_index, card) in cards.iter().enumerate() {
        sink.buf
            .push_static("<section class=\"kxed-account-card\" id=\"");
        sink.buf.push_attr_escaped(&card_id(card_index));
        sink.buf.push_static("\">");
        for &(block_index, block) in &card.items {
            render_block(block_index, block, csrf, lang, hook_view, sink);
        }
        sink.buf.push_static("</section>");
    }
    sink.buf.push_static("</div>");

    for view in after_cards {
        view.render_to(sink);
    }
    hooks::render_slot(hook_view, AccountHook::PageAfter, sink);
    sink.buf.push_static("</div></div>");
}

pub(super) struct UserLine {
    display_name: String,
    username: String,
}

impl UserLine {
    pub(super) fn new(display_name: &str, username: &str) -> Self {
        Self {
            display_name: display_name.to_owned(),
            username: username.to_owned(),
        }
    }
}

impl RenderSsr for UserLine {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        let shown = match self.display_name.trim() {
            "" => self.username.as_str(),
            name => name,
        };
        let initial: String = shown.chars().take(1).collect();
        sink.buf
            .push_static("<p class=\"kxed-account-user\"><span class=\"kxed-account-avatar\" aria-hidden=\"true\">");
        sink.buf.push_escaped(&initial);
        sink.buf
            .push_static("</span><span class=\"kxed-account-user-name\">");
        sink.buf.push_escaped(shown);
        sink.buf.push_static("</span>");
        if shown != self.username {
            sink.buf.push_static("<span>@");
            sink.buf.push_escaped(&self.username);
            sink.buf.push_static("</span>");
        }
        sink.buf.push_static("</p>");
    }
}

fn card_id(index: usize) -> String {
    format!("kxed-account-card-{index}")
}
