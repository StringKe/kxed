use super::{DashboardContract, ErasedWidget, WidgetData};
use crate::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::{
    Action, ClosureCtx, ComponentEvent, Dashboard, EventCtx, Html, Language, LiveComponent,
    LiveError, LiveResult, MountCtx, RenderCtx, ResourcePage, Style, ViewState, Viewer, WarnWindow,
    Widget, WidgetChrome, WidgetStatus,
};
use serde_json::Value;
use std::marker::PhantomData;
use std::sync::LazyLock;

/// 页头刷新按钮发出的动作：全部卡片按同一个 viewer 重新取数。
pub const ACTION_REFRESH: &str = "$dashboard.refresh";

/// 数据源故障时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static LOAD_FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

struct Slot {
    widget: Box<dyn ErasedWidget>,
    data: Value,
    status: WidgetStatus,
}

impl Slot {
    /// 刷新时依赖暂时故障只把上一次的读数标成过期；无权与不存在是终局，读数随之撤下。
    fn settle(&mut self, result: Result<WidgetData, ResourceError>, language: &Language) {
        let error = match result {
            Ok(WidgetData {
                value,
                updated_at,
                stale,
            }) => {
                let state = if value.is_some() {
                    ViewState::Ready
                } else {
                    ViewState::Empty
                };
                self.data = value.unwrap_or(Value::Null);
                self.status = WidgetStatus {
                    state,
                    updated_at,
                    stale,
                };
                return;
            }
            Err(error) => error,
        };
        if read_failed(&error) {
            if let Some(suppressed) = LOAD_FAILURES.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    %error,
                    suppressed,
                    "Fly dashboard widget failed to load"
                );
            }
            if self.status.state == ViewState::Ready {
                self.status.stale = true;
                return;
            }
        }
        self.data = Value::Null;
        self.status = WidgetStatus::new(failure_state(&error, language));
    }
}

/// 卡片取数只读不写，`Unconfirmed` 的「可能已经生效」不成立；`From<DbErr>` 把可能执行过的查询归到它，
/// 与 `Failed` 同样按读取失败处理。
fn read_failed(error: &ResourceError) -> bool {
    matches!(
        error.kind(),
        ResourceErrorKind::Failed | ResourceErrorKind::Unconfirmed
    )
}

/// 依赖故障的原文可能带连接串或 SQL，卡片只说读取失败；其余种类的文案本来就写给用户看。
fn failure_state(error: &ResourceError, language: &Language) -> ViewState {
    match error.kind() {
        ResourceErrorKind::Denied => ViewState::Forbidden,
        ResourceErrorKind::NotFound => ViewState::NotFound,
        _ if read_failed(error) => ViewState::Error(String::new()),
        _ => ViewState::Error(error.localized_message(language)),
    }
}

/// 把页面裁决的状态交给 SDUI 外壳，应用的 widget 不必知道状态从哪来。
struct Hosted {
    inner: Box<dyn Widget>,
    status: WidgetStatus,
}

impl Widget for Hosted {
    fn chrome(&self) -> &WidgetChrome {
        self.inner.chrome()
    }

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.inner.body(ctx)
    }

    fn status(&self, _ctx: &ClosureCtx<'_>) -> Option<WidgetStatus> {
        Some(self.status.clone())
    }
}

/// `Panel::dashboard` 注册的页面组件。取数只发生在 mount 与刷新事件里，render 是同步的。
pub struct DashboardPage<D> {
    slots: Vec<Slot>,
    /// `title` 与 `heading` 没有 ctx，名字按 mount 存下的语言取。
    language: Language,
    contract: PhantomData<fn() -> D>,
}

impl<D: DashboardContract> DashboardPage<D> {
    pub fn make(contract: D) -> Self {
        let slots = contract
            .widgets()
            .0
            .into_iter()
            .map(|widget| Slot {
                widget,
                data: Value::Null,
                status: WidgetStatus::new(ViewState::Loading),
            })
            .collect();
        Self {
            slots,
            language: Language::default(),
            contract: PhantomData,
        }
    }

    /// 全部卡片并发取数，各自落下结果，一块卡片的失败不会让整页出错。
    async fn load(&mut self, viewer: &Viewer) {
        let loads = self.slots.iter().map(|slot| slot.widget.load(viewer));
        let results = futures_util::future::join_all(loads).await;
        for (slot, result) in self.slots.iter_mut().zip(results) {
            slot.settle(result, &self.language);
        }
    }
}

impl<D: DashboardContract> LiveComponent for DashboardPage<D> {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        let viewer = ctx.viewer().clone();
        self.load(&viewer).await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            ACTION_REFRESH => {
                let viewer = ctx.viewer().clone();
                self.load(&viewer).await;
                Ok(())
            }
            target => Err(LiveError::not_found(format!("unknown event {target}"))),
        }
    }

    fn title(&self) -> Option<String> {
        Some(D::label(&self.language))
    }

    fn heading(&self) -> Option<String> {
        Some(D::label(&self.language))
    }

    fn subheading(&self) -> Option<String> {
        D::description(&self.language)
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let label = D::label(&ctx);
        let mut page = ResourcePage::make(label.clone()).title(label);
        if let Some(description) = D::description(&ctx) {
            page = page.subheading(description);
        }
        if let Some(refresh) = D::refresh_label(&ctx) {
            page = page.action(Action::make(ACTION_REFRESH).label(refresh));
        }
        let dashboard = self.slots.iter().fold(
            Dashboard::make(String::new()).page(page),
            |dashboard, slot| {
                dashboard.widget(Hosted {
                    inner: slot.widget.widget(&slot.data),
                    status: slot.status.clone(),
                })
            },
        );
        LiveComponent::render(&dashboard, ctx)
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
