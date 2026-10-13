use kxed::plugins::livecell::elements::{HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    Action, ComponentEvent, EventContext, FileUpload, Html, LiveComponent, LiveResult,
    MountContext, RenderContext, Repeater, Schema, SchemaRender, Select, SelectOption, Step,
    TextInput, TopicMessage, UploadTokenKey, Wizard,
};
use kxed::serde_json;

/// `LivecellRuntime::publish` 发到这个 topic 的消息由订阅页各自的 `info` 处理。
pub const ANNOUNCEMENTS: &str = "cluster:announcements";

pub struct ClusterPage {
    pub title: String,
    pub note: String,
    pub status: String,
    pub announcement: String,
    pub avatar: Option<serde_json::Value>,
    pub token_key: UploadTokenKey,
}

impl ClusterPage {
    pub fn new(token_key: UploadTokenKey) -> Self {
        Self {
            title: String::new(),
            note: String::new(),
            status: String::new(),
            announcement: String::new(),
            avatar: None,
            token_key,
        }
    }
}

impl LiveComponent for ClusterPage {
    async fn mount(&mut self, context: &mut MountContext<'_>) -> LiveResult {
        // cluster smoke 用这个 topic 证明 push 能跨进程扇出到另一个进程持有的连接。
        context.subscribe("cluster:broadcast");
        context.subscribe(ANNOUNCEMENTS);
        Ok(())
    }

    /// 消息在持有这个 page 的进程上执行：别的进程 `publish` 时只有消息过 mesh，渲染在本机完成。
    async fn info(&mut self, message: &TopicMessage, _context: &mut EventContext<'_>) -> LiveResult {
        self.announcement = message.decode()?;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, context: &mut EventContext<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:title" => {
                self.title = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
            "field:note" => {
                self.note = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
            "field:status" => {
                self.status = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
            "field:avatar" => {
                self.avatar = Some(event.payload["value"].clone());
            }
            "save" => {
                context.notify("success", "Cluster form saved");
            }
            "noop" => {}
            _ => {}
        }
        Ok(())
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Livecell Cluster Demo")))
            .child(render_cluster_form(context, &self.note, &self.token_key))
            .child(HtmlP::new().child(Html::text(&format!("Note: {}", self.note))))
            .child(HtmlP::new().child(Html::text(&format!(
                "Announcement: {}",
                self.announcement
            ))))
            .to_html()
    }
}

pub fn render_cluster_form(
    context: RenderContext<'_>,
    note: &str,
    token_key: &UploadTokenKey,
) -> Html {
    // 字段值由浏览器写回，只认本集群为同一租户签发的上传 token
    let key = token_key.clone();
    let avatar = FileUpload::make("avatar")
        .label("Avatar")
        .accept("image/*")
        .verify_token(move |token, viewer| key.open(token, viewer).is_some());
    Html::fragment([
        context.render(Wizard::make("wizard").steps([
            Step::make("Profile").schema(Schema::new().component(TextInput::make("title").live())),
            Step::make("Team").schema(Schema::new().component(TextInput::make("role").live())),
        ])),
        context.render(
            Repeater::make("members")
                .label("Members")
                .schema(Schema::new().component(TextInput::make("email").live())),
        ),
        context.render(
            Select::make("status")
                .label("Status")
                .options([
                    SelectOption::new("open", "Open"),
                    SelectOption::new("closed", "Closed"),
                ])
                .searchable()
                .live(),
        ),
        // 非 live 字段仅在表单整批提交时传递
        context.render(TextInput::make("note").label("Note").value(note)),
        context.render(avatar),
        context.render(Action::make("save").label("Save")),
    ])
}
