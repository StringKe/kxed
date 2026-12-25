//! 旧表单清理：页面卸载、导航离页、同页替换 `FormState` 与 `clear_watchers` 后，旧回调立即释放且不再触发。

use kxed_livecell::sdui::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct DropCounter(Arc<AtomicUsize>);

impl Drop for DropCounter {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct SwitchableFormPage {
    form: FormState,
    generation: usize,
    fired: Arc<Mutex<Vec<String>>>,
    dropped: Arc<AtomicUsize>,
}

impl SwitchableFormPage {
    fn new(fired: Arc<Mutex<Vec<String>>>, dropped: Arc<AtomicUsize>) -> Self {
        let mut page = Self {
            form: FormState::new(),
            generation: 0,
            fired,
            dropped,
        };
        page.install_form(1);
        page
    }

    fn install_form(&mut self, generation: usize) {
        self.generation = generation;
        let fired = self.fired.clone();
        let guard = DropCounter(self.dropped.clone());
        let mut form = FormState::new().on_change("game", move |change, form| {
            let _keep = &guard;
            fired.lock().unwrap().push(format!(
                "gen{generation}:{}",
                change.as_str().unwrap_or_default()
            ));
            form.clear("match_id");
        });
        form.fill(json!({"game": "teen_patti", "match_id": "TP-101"}));
        self.form = form;
    }
}

impl LiveComponent for SwitchableFormPage {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.form.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        match event.target.as_str() {
            "switch_form" => {
                self.install_form(self.generation + 1);
                Ok(())
            }
            "clear_watchers" => {
                self.form.clear_watchers();
                Ok(())
            }
            "leave" => {
                ctx.navigate("/other");
                Ok(())
            }
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        ctx.render(
            Schema::new()
                .component(
                    Select::make("game")
                        .options([
                            SelectOption::new("teen_patti", "印度三张牌"),
                            SelectOption::new("ak47", "AK47"),
                            SelectOption::new("rummy", "拉米"),
                        ])
                        .live(),
                )
                .component(TextInput::make("match_id")),
        )
    }
}

struct OtherPage;

impl LiveComponent for OtherPage {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        view! { <p>"other"</p> }
    }
}

/// 旧表单清理：同页换表单、清空监听与导航卸载后，旧回调立即释放（零泄漏）且不再被触发。
#[tokio::test]
async fn old_form_cleanup_drops_callbacks_on_unload_and_form_switch() {
    let fired = Arc::new(Mutex::new(Vec::new()));
    let dropped = Arc::new(AtomicUsize::new(0));
    let runtime = LivecellRuntime::default();
    {
        let fired = fired.clone();
        let dropped = dropped.clone();
        runtime
            .page("/switchable", move || {
                SwitchableFormPage::new(fired.clone(), dropped.clone())
            })
            .unwrap();
    }
    runtime.page("/other", || OtherPage).unwrap();

    // `runtime.page` 注册时会构造一次临时组件扫描 procedure_uses 并立即释放。
    let baseline = dropped.load(Ordering::SeqCst);

    let mut page = runtime
        .test("/switchable", Viewer::anonymous())
        .await
        .unwrap();
    page.call(FIELD_SELECT, [json!("game"), json!("ak47")])
        .await
        .unwrap();
    assert_eq!(*fired.lock().unwrap(), vec!["gen1:ak47"]);
    assert_eq!(dropped.load(Ordering::SeqCst), baseline);

    // 换表单：gen1 的 FormState 被替换，旧回调立刻 drop，不再触发。
    page.call("switch_form", []).await.unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), baseline + 1);
    page.call(FIELD_SELECT, [json!("game"), json!("rummy")])
        .await
        .unwrap();
    assert_eq!(*fired.lock().unwrap(), vec!["gen1:ak47", "gen2:rummy"]);

    // 显式清空回调：gen2 回调立刻 drop，后续字段改动不再触发。
    page.call("clear_watchers", []).await.unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), baseline + 2);
    page.call(FIELD_SELECT, [json!("game"), json!("teen_patti")])
        .await
        .unwrap();
    assert_eq!(*fired.lock().unwrap(), vec!["gen1:ak47", "gen2:rummy"]);

    // 重新切出 gen3 后导航离开页面：旧页卸载，gen3 回调随之 drop，发向新页的同类事件也不再触发旧回调。
    page.call("switch_form", []).await.unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), baseline + 2);
    let nav = page.call("leave", []).await.unwrap();
    assert_eq!(nav.error, None);
    assert_eq!(dropped.load(Ordering::SeqCst), baseline + 3);
    page.call(FIELD_SELECT, [json!("game"), json!("ak47")])
        .await
        .unwrap();
    assert_eq!(*fired.lock().unwrap(), vec!["gen1:ak47", "gen2:rummy"]);
}
