//! 工作区布局：顶栏（品牌与返回入口）、左侧分组导航、右侧一组卡片。带标题的表单各占一张卡片，同组的后续表单（逐个租户的切换按钮）并进上一张卡片。

use super::hooks::{self, AccountHookView};
use super::page::{AccountBlock, AccountNavItem};
use crate::hooks::AccountHook;
use crate::sdui::{icons, view, Lazy, RenderSink, RenderSsr};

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
        AccountBlock::Form(form) => form.render_to(csrf, &index.to_string(), lang, hook_view, sink),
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
    let lead_ref = lead.as_slice();
    let cards_ref = cards.as_slice();
    let has_cards = !cards.is_empty();
    view! {
        <div class="kxed-account-content">
            {Lazy::new(|s| hooks::render_slot(hook_view, AccountHook::PageBefore, s))}
            @if let Some(subheading) = subheading {
                <p class="kxed-account-note">{subheading}</p>
            }
            {Lazy::new(|s| {
                hooks::render_feedback(feedback, s);
                for block in lead_ref {
                    render_block(0, block, csrf, lang, hook_view, s);
                }
            })}
            @if has_cards {
                <div class="kxed-account-cards">
                    {Lazy::new(|s| {
                        for (card_index, card) in cards_ref.iter().enumerate() {
                            let id = card_id(card_index);
                            view! {
                                <section class="kxed-account-card" id={&id}>
                                    {Lazy::new(|s| {
                                        for &(block_index, block) in &card.items {
                                            render_block(block_index, block, csrf, lang, hook_view, s);
                                        }
                                    })}
                                </section>
                            }
                            .render_to(s);
                        }
                    })}
                </div>
            }
            {Lazy::new(|s| {
                for view in after_cards {
                    view.render_to(s);
                }
                hooks::render_slot(hook_view, AccountHook::PageAfter, s);
            })}
        </div>
    }
    .render_to(sink);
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
    let lead_ref = lead.as_slice();
    let cards_ref = cards.as_slice();
    let (href, label) = parts.back;
    let title = parts.title;
    let subheading = parts.subheading;
    let brand = parts.brand;
    let fallback_heading = parts.brand_title.unwrap_or(parts.title);
    let feedback = parts.feedback;
    let nav = parts.nav;

    view! {
        <div class="kxed-account-workspace">
            <header class="kxed-account-bar">
                <div class="kxed-account-bar-inner">
                    <div class="kxed-account-brand">
                        @if let Some(brand) = brand {
                            {Lazy::new(|s| brand.render_to(s))}
                        } else {
                            <span class="kxed-account-brand-fallback">
                                <span class="kxed-account-brand-mark" aria-hidden="true">
                                    {icons::user()}
                                </span>
                                <span class="kxed-account-brand-title">{fallback_heading}</span>
                            </span>
                        }
                    </div>
                    <a class="kxed-button kxed-button-default kxed-account-back" href={href}>{label}</a>
                </div>
            </header>
            <div class="kxed-account-shell">
                <div class="kxed-account-intro">
                    {Lazy::new(|s| hooks::render_slot(hook_view, AccountHook::PageBefore, s))}
                    <h1 class="kxed-account-title">{title}</h1>
                    @if let Some(subheading) = subheading {
                        <p class="kxed-account-note">{subheading}</p>
                    }
                    {Lazy::new(|s| {
                        hooks::render_feedback(feedback, s);
                        for block in lead_ref {
                            render_block(0, block, csrf, lang, hook_view, s);
                        }
                    })}
                </div>
                {Lazy::new(|s| hooks::render_slot(hook_view, AccountHook::WorkspaceNavBefore, s))}
                <nav class="kxed-account-nav" aria-label={title}>
                    {Lazy::new(|s| match nav {
                        Some(items) => {
                            for item in items {
                                let divider = item.divider_before;
                                let current = item.current.then_some("page");
                                view! {
                                    @if divider {
                                        <span class="kxed-account-nav-divider" aria-hidden="true"></span>
                                    }
                                    <a class="kxed-account-nav-link" aria-current={current} href={item.href.as_str()}>
                                        {item.label.as_str()}
                                    </a>
                                }
                                .render_to(s);
                            }
                        }
                        None => {
                            for (index, card) in cards_ref.iter().enumerate() {
                                if let Some(card_label) = card.label {
                                    let href = format!("#{}", card_id(index));
                                    view! {
                                        <a class="kxed-account-nav-link" href={&href}>{card_label}</a>
                                    }
                                    .render_to(s);
                                }
                            }
                        }
                    })}
                </nav>
                {Lazy::new(|s| hooks::render_slot(hook_view, AccountHook::WorkspaceNavAfter, s))}
                <div class="kxed-account-cards">
                    {Lazy::new(|s| {
                        for (card_index, card) in cards_ref.iter().enumerate() {
                            let id = card_id(card_index);
                            view! {
                                <section class="kxed-account-card" id={&id}>
                                    {Lazy::new(|s| {
                                        for &(block_index, block) in &card.items {
                                            render_block(block_index, block, csrf, lang, hook_view, s);
                                        }
                                    })}
                                </section>
                            }
                            .render_to(s);
                        }
                    })}
                </div>
                {Lazy::new(|s| {
                    for view in after_cards {
                        view.render_to(s);
                    }
                    hooks::render_slot(hook_view, AccountHook::PageAfter, s);
                })}
            </div>
        </div>
    }
    .render_to(sink);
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
        let show_handle = shown != self.username;
        let handle = format!("@{}", self.username);
        let handle_ref = handle.as_str();
        view! {
            <p class="kxed-account-user">
                <span class="kxed-account-avatar" aria-hidden="true">{&initial}</span>
                <span class="kxed-account-user-name">{shown}</span>
                @if show_handle {
                    <span>{handle_ref}</span>
                }
            </p>
        }
        .render_to(sink);
    }
}

fn card_id(index: usize) -> String {
    format!("kxed-account-card-{index}")
}
