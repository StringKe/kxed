use kxed_livecell::sdui::*;
use std::sync::Arc;
use std::sync::Mutex;

/// 记录 mount reason 的表单页：一个 live 字段、一个非 live 字段、一个多选 combobox 与一个 file upload，覆盖 restore 标记的全部分支。
pub(super) struct FormPage {
    pub(super) reasons: Arc<Mutex<Vec<MountReason>>>,
}

impl LiveComponent for FormPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.reasons.lock().unwrap().push(ctx.reason());
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        (
            ctx.render(TextInput::make("name").live()),
            ctx.render(TextInput::make("note")),
            ctx.render(
                Select::make("region")
                    .options([SelectOption::new("eu", "EU"), SelectOption::new("us", "US")])
                    .multiple()
                    .searchable(),
            ),
            ctx.render(FileUpload::make("attachment")),
        )
    }
}

pub(super) fn form_runtime(reasons: Arc<Mutex<Vec<MountReason>>>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime
        .page("/form", move || FormPage {
            reasons: reasons.clone(),
        })
        .unwrap();
    runtime
}

pub(super) fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect")
}

pub(super) const STORE_SCRIPT: &str =
    "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">";

/// 敏感字段页：password 默认敏感，显式 restorable() 的 password 回到默认行为。
pub(super) struct SecretsPage;

impl LiveComponent for SecretsPage {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        (
            ctx.render(TextInput::make("name").live()),
            ctx.render(TextInput::make("password").password().live()),
            ctx.render(TextInput::make("pin").password().restorable()),
        )
    }
}
