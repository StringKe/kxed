//! 工作区布局：顶栏（品牌与返回入口）、左侧分组导航、右侧一组卡片。带标题的表单各占一张卡片，同组的后续表单（逐个租户的切换按钮）并进上一张卡片。

use super::page::AccountBlock;
use crate::sdui::{
    Html, HtmlA, HtmlDiv, HtmlH1, HtmlHeader, HtmlNav, HtmlP, HtmlSection, HtmlSpan, ToHtml,
};

pub(super) struct Parts<'a> {
    pub title: &'a str,
    pub subheading: Option<String>,
    pub brand: Option<Html>,
    pub back: (String, String),
    pub feedback: Option<Html>,
}

struct Card {
    label: Option<String>,
    body: Vec<Html>,
}

pub(super) fn render(parts: Parts<'_>, blocks: Vec<AccountBlock>, csrf: &str, lang: &str) -> Html {
    let mut lead = Vec::new();
    let mut cards: Vec<Card> = Vec::new();
    for (index, block) in blocks.into_iter().enumerate() {
        match block {
            AccountBlock::Form(form) => {
                let label = form.heading.clone();
                let continued = form.continues;
                let html = form.render(csrf, index, lang);
                match cards.last_mut() {
                    Some(card) if continued => card.body.push(html),
                    _ => cards.push(Card {
                        label,
                        body: vec![html],
                    }),
                }
            }
            AccountBlock::Card(label, html) => cards.push(Card {
                label: Some(label),
                body: vec![html],
            }),
            AccountBlock::Content(html) => match cards.last_mut() {
                Some(card) => card.body.push(html),
                None => lead.push(html),
            },
        }
    }
    let nav: Vec<Html> = cards
        .iter()
        .enumerate()
        .filter_map(|(index, card)| {
            card.label.as_ref().map(|label| {
                HtmlA::new()
                    .class("kxed-account-nav-link")
                    .href(format!("#{}", card_id(index)))
                    .child(Html::text(label))
                    .to_html()
            })
        })
        .collect();
    let (href, label) = parts.back;
    let mut bar = HtmlHeader::new().class("kxed-account-bar");
    if let Some(brand) = parts.brand {
        bar = bar.child(HtmlDiv::new().class("kxed-account-brand").child(brand));
    }
    bar = bar.child(
        HtmlA::new()
            .class("kxed-button kxed-color-default kxed-account-back")
            .href(href)
            .child(Html::text(&label)),
    );
    let mut intro = HtmlDiv::new().class("kxed-account-intro").child(
        HtmlH1::new()
            .class("kxed-account-title")
            .child(Html::text(parts.title)),
    );
    if let Some(subheading) = parts.subheading {
        intro = intro.child(
            HtmlP::new()
                .class("kxed-account-note")
                .child(Html::text(&subheading)),
        );
    }
    let intro = intro.children(parts.feedback).children(lead);
    let cards = cards.into_iter().enumerate().map(|(index, card)| {
        HtmlSection::new()
            .class("kxed-account-card")
            .id(card_id(index))
            .children(card.body)
            .to_html()
    });
    let shell = HtmlDiv::new()
        .class("kxed-account-shell")
        .child(intro)
        .child(
            HtmlNav::new()
                .class("kxed-account-nav")
                .aria("label", parts.title)
                .children(nav),
        )
        .child(HtmlDiv::new().class("kxed-account-cards").children(cards));
    HtmlDiv::new()
        .class("kxed-account-workspace")
        .child(bar)
        .child(shell)
        .to_html()
}

pub(super) fn user_line(display_name: &str, username: &str) -> Html {
    let shown = match display_name.trim() {
        "" => username,
        name => name,
    };
    let initial: String = shown.chars().take(1).collect();
    let mut line = HtmlP::new()
        .class("kxed-account-user")
        .child(
            HtmlSpan::new()
                .class("kxed-account-avatar")
                .aria("hidden", "true")
                .child(Html::text(&initial)),
        )
        .child(
            HtmlSpan::new()
                .class("kxed-account-user-name")
                .child(Html::text(shown)),
        );
    if shown != username {
        line = line.child(HtmlSpan::new().child(Html::text(&format!("@{username}"))));
    }
    line.to_html()
}

fn card_id(index: usize) -> String {
    format!("kxed-account-card-{index}")
}
