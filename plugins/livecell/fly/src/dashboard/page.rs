use super::{DashboardContract, ErasedWidget, Reading, WidgetData};
use crate::{ResourceError, ResourceErrorKind};
use futures_util::stream::{self, StreamExt};
use kxed_livecell_sdui::{
    Action, ClosureCtx, ComponentEvent, ComponentOperation, Dashboard, EventCtx, Html, Language,
    LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, ResourcePage, Style, ViewState,
    Viewer, WarnWindow, Widget, WidgetChrome, WidgetStatus,
};
use serde_json::{json, Value};
use std::marker::PhantomData;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

/// 页头刷新按钮发出的动作：全部卡片按同一个 viewer 重新取数。
pub const ACTION_REFRESH: &str = "$dashboard.refresh";

/// 读取失败的卡片上重试按钮发出的动作，实参是卡片在清单里的序号，只重取这一块。
pub const ACTION_RETRY: &str = "$dashboard.retry";

/// 同一页同时在途的卡片取数上限：卡片再多，一次进入或刷新也不会一下占满连接池。
pub const WIDGET_LOAD_CONCURRENCY: usize = 4;

/// 一轮取数从开始算起的期限。到期还没取完的卡片按读取失败显示并带重试，慢卡片不拖住整页。
pub const WIDGET_LOAD_TIMEOUT: Duration = Duration::from_secs(5);

/// 数据源故障时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static LOAD_FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

struct Slot {
    widget: Box<dyn ErasedWidget>,
    data: Option<Reading>,
    status: WidgetStatus,
}

impl Slot {
    /// 刷新时依赖暂时故障只把上一次的读数标成过期；无权与不存在是终局，读数随之撤下。
    fn settle(
        &mut self,
        result: Result<WidgetData<Reading>, ResourceError>,
        language: &Language,
        index: usize,
    ) {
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
                self.data = value;
                let status = WidgetStatus::new(state).with_stale(stale);
                self.status = match updated_at {
                    Some(time) => status.with_updated_at(time),
                    None => status,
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
        self.data = None;
        let state = failure_state(&error, language);
        self.status = match state {
            ViewState::Error(_) => {
                WidgetStatus::new(state).with_retry(ACTION_RETRY, vec![json!(index)])
            }
            state => WidgetStatus::new(state),
        };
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

/// 重试按钮带的卡片序号；数字与数字字符串都接受，与表格行序号的解析一致。
fn retry_index(event: &ComponentEvent) -> Option<usize> {
    let ComponentOperation::Call { params, .. } = &event.operation else {
        return None;
    };
    match params.first()? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
    .and_then(|index| usize::try_from(index).ok())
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

/// `Panel::dashboard` 注册的页面组件。取数只发生在 mount、刷新与重试事件里，render 是同步的。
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
                data: None,
                status: WidgetStatus::new(ViewState::Loading),
            })
            .collect();
        Self {
            slots,
            language: Language::default(),
            contract: PhantomData,
        }
    }

    /// 选中的卡片按 `WIDGET_LOAD_CONCURRENCY` 限流取数，共用一个 `WIDGET_LOAD_TIMEOUT` 期限，
    /// 各自落下结果，一块卡片的失败或超时不会让整页出错。
    async fn load(&mut self, viewer: &Viewer, picked: Vec<usize>) {
        let deadline = Instant::now() + WIDGET_LOAD_TIMEOUT;
        // 先收成 Vec 再进 stream：stream 里留着借用参数的闭包时，mount 的 future 证明不了 Send。
        let loads: Vec<_> = picked
            .iter()
            .map(|&index| timeout_at(deadline, self.slots[index].widget.load(viewer)))
            .collect();
        let outcomes: Vec<_> = stream::iter(loads)
            .buffered(WIDGET_LOAD_CONCURRENCY)
            .collect()
            .await;
        for (index, outcome) in picked.into_iter().zip(outcomes) {
            let result = outcome
                .unwrap_or_else(|_| Err(ResourceError::failed("Dashboard widget load timed out")));
            self.slots[index].settle(result, &self.language, index);
        }
    }

    fn all(&self) -> Vec<usize> {
        (0..self.slots.len()).collect()
    }
}

impl<D: DashboardContract> LiveComponent for DashboardPage<D> {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        let viewer = ctx.viewer().clone();
        self.load(&viewer, self.all()).await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let picked = match event.target.as_str() {
            ACTION_REFRESH => self.all(),
            ACTION_RETRY => {
                let index = retry_index(&event)
                    .filter(|index| *index < self.slots.len())
                    .ok_or_else(|| LiveError::invalid("dashboard retry names no widget"))?;
                vec![index]
            }
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        };
        let viewer = ctx.viewer().clone();
        self.load(&viewer, picked).await;
        Ok(())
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
                    inner: slot.widget.build(slot.data.as_deref()),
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
