use super::super::hooks::{self, AccountHookNode, AccountHookView};
use super::super::{workspace, FormBlockNode};
use super::{AccountBlock, AccountPage, ACCOUNT_FORM_STYLE, ACCOUNT_WORKSPACE_STYLE};
use crate::hooks::AccountHook;
use crate::sdui::schema::SchemaNode;
use crate::sdui::{view, Lazy, RenderCtx, RenderSink, RenderSsr};
use crate::{Layout, StaticDocumentOptions};

impl AccountPage {
    pub(super) fn document_with_options(
        self,
        layout: &Layout,
        csrf: &str,
        inline_core_styles: bool,
        ctx: Option<&RenderCtx<'_>>,
        base: &str,
    ) -> String {
        let has_workspace = self.workspace.is_some();
        let mut extra_styles = Vec::with_capacity(self.styles.len() + 2);
        extra_styles.push(ACCOUNT_FORM_STYLE);
        if has_workspace {
            extra_styles.push(ACCOUNT_WORKSPACE_STYLE);
        }
        extra_styles.extend(self.styles);
        let hook_meta = hooks::document_hook_meta(ctx);
        let title = self.title;
        let lang = self.lang;
        let dir = self.dir;
        let head = self.head;
        let class = self.class;
        let mut options = StaticDocumentOptions::new(&title)
            .with_lang(&lang)
            .with_body_class("kxed-account-body")
            .with_scripts(false)
            .with_inline_core_styles(inline_core_styles)
            .with_extra_styles(&extra_styles)
            .with_extra_head(&head);
        if let Some(dir) = dir.as_deref() {
            options = options.with_dir(dir);
        }
        if let Some(meta) = hook_meta.as_ref() {
            options = options.with_hook_meta(meta);
        }

        let wrapper_class = if class.is_empty() {
            "kxed-account-page".to_owned()
        } else {
            format!("kxed-account-page {class}")
        };
        let hook_view = ctx.map(|c| AccountHookView::new(c, base, csrf));

        match self.workspace {
            Some(back) => {
                let subheading = self.subheading;
                let brand = self.brand;
                let brand_title = self.brand_title;
                let nav = self.nav;
                let feedback = self.feedback;
                let blocks = self.blocks;
                let after_cards = self.after_cards;
                let wrapper_class_ref = wrapper_class.as_str();
                let title_ref = title.as_str();
                let subheading_ref = subheading.as_deref();
                let brand_ref = brand.as_deref();
                let brand_title_ref = brand_title.as_deref();
                let nav_ref = nav.as_deref();
                let back_href = back.0.as_str();
                let back_label = back.1.as_str();
                let feedback_ref = feedback.as_ref();
                let blocks_ref = blocks.as_slice();
                let after_cards_ref = after_cards.as_slice();
                let lang_ref = lang.as_str();
                let body = Lazy(|sink: &mut RenderSink<'_>| {
                    view! {
                        <div class={wrapper_class_ref}>
                            {Lazy::new(|s| {
                                workspace::render(
                                    workspace::Parts {
                                        title: title_ref,
                                        subheading: subheading_ref,
                                        brand: brand_ref,
                                        brand_title: brand_title_ref,
                                        nav: nav_ref,
                                        back: (back_href, back_label),
                                        feedback: feedback_ref,
                                    },
                                    blocks_ref,
                                    after_cards_ref,
                                    csrf,
                                    lang_ref,
                                    hook_view,
                                    s,
                                );
                            })}
                        </div>
                    }
                    .render_to(sink);
                });
                layout.static_document(options, body)
            }
            None => {
                let heading = (!self.headless).then_some(title.as_str());
                let mut page =
                    hooks::single_page(heading, self.subheading, self.brand, self.feedback);
                if ctx.is_some() {
                    page = page.child(AccountHookNode {
                        slot: AccountHook::PageBefore,
                        base: base.to_owned(),
                        csrf: csrf.to_owned(),
                    });
                }
                for (index, block) in self.blocks.into_iter().enumerate() {
                    match block {
                        AccountBlock::Form(form) => {
                            page = page.child(FormBlockNode {
                                form,
                                csrf: csrf.to_owned(),
                                index,
                                lang: lang.clone(),
                                base: base.to_owned(),
                            });
                        }
                        AccountBlock::Card(_, view) | AccountBlock::Content(view) => {
                            page = page.child(SchemaNode::view(view));
                        }
                    }
                }
                for view in self.after_cards {
                    page = page.child(SchemaNode::view(view));
                }
                if ctx.is_some() {
                    page = page.child(AccountHookNode {
                        slot: AccountHook::PageAfter,
                        base: base.to_owned(),
                        csrf: csrf.to_owned(),
                    });
                }
                let wrapper_class_ref = wrapper_class.as_str();
                let page_ref = &page;
                let body = Lazy(|sink: &mut RenderSink<'_>| {
                    view! {
                        <div class={wrapper_class_ref}>
                            {Lazy::new(|s| hooks::render_single_page(page_ref, ctx, s))}
                        </div>
                    }
                    .render_to(sink);
                });
                layout.static_document(options, body)
            }
        }
    }
}
