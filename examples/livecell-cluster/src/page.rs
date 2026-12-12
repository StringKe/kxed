use kxed::plugins::livecell::sdui::{
    Action, ComponentEvent, EventCtx, FileUpload, Lazy, LiveComponent, LiveResult, MountCtx,
    RenderCtx, RenderSink, RenderSsr as _, Repeater, Schema, SchemaRender, Select, SelectOption,
    Step, TextInput, TopicMessage, UploadTokenKey, Wizard,
};
use kxed::serde_json;
use kxed::view::view;

/// `LivecellRuntime::publish` 发到这个 topic 的消息由订阅页各自的 `info` 处理。
pub const ANNOUNCEMENTS: &str = "cluster:announcements";

pub struct ClusterPage {
    pub title: String,
    pub note: String,
    pub status: String,
    pub announcement: String,
    pub avatar: Option<serde_json::Value>,
    pub token_key: UploadTokenKey,
    pub upload_dir: Option<std::path::PathBuf>,
}

impl ClusterPage {
    pub fn new(token_key: UploadTokenKey, upload_dir: Option<std::path::PathBuf>) -> Self {
        Self {
            title: String::new(),
            note: String::new(),
            status: String::new(),
            announcement: String::new(),
            avatar: None,
            token_key,
            upload_dir,
        }
    }
}

impl LiveComponent for ClusterPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        // cluster smoke 用这个 topic 证明 push 能跨进程扇出到另一个进程持有的连接。
        ctx.subscribe("cluster:broadcast");
        ctx.subscribe(ANNOUNCEMENTS);
        Ok(())
    }

    /// 消息在持有这个 page 的进程上执行：别的进程 `publish` 时只有消息过 mesh，渲染在本机完成。
    async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.announcement = message.decode()?;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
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
                ctx.notify("success", "Cluster form saved");
            }
            "save-to-disk" => {
                let dir = self.upload_dir.clone().ok_or_else(|| {
                    kxed::plugins::livecell::LiveError::invalid(
                        "local upload directory is not configured",
                    )
                })?;
                let note = self.note.clone();
                kxed::tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                    use std::io::Write;
                    let mut file = std::fs::File::create(dir.join("page-note.txt"))?;
                    file.write_all(note.as_bytes())?;
                    file.sync_all()
                })
                .await
                .map_err(|error| {
                    kxed::plugins::livecell::LiveError::unavailable(error.to_string())
                })?
                .map_err(|error| {
                    kxed::plugins::livecell::LiveError::unavailable(error.to_string())
                })?;
                ctx.notify("success", "Cluster note saved to disk");
            }
            "noop" => {}
            target if stored_only(target) => {}
            target => {
                return Err(kxed::plugins::livecell::LiveError::not_found(format!(
                    "unknown event {target}"
                )))
            }
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let note = &self.note;
        let announcement = &self.announcement;
        view! {
            <section>
                <h1>"Livecell Cluster Demo"</h1>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    render_cluster_form(ctx, note, &self.token_key, sink);
                })}
                <p>{format!("Note: {note}")}</p>
                <p>{format!("Announcement: {announcement}")}</p>
            </section>
        }
        .render_to(sink);
    }
}

/// 表单里只进字段存储、页面不另存的 live 字段：Wizard 的 `role` 与 Repeater `members` 的各行。其余 `field:` 事件不是本页字段。
fn stored_only(target: &str) -> bool {
    let Some(path) = target.strip_prefix("field:") else {
        return false;
    };
    matches!(path.split('.').next(), Some("role" | "members"))
}

pub fn render_cluster_form(
    ctx: RenderCtx<'_>,
    note: &str,
    token_key: &UploadTokenKey,
    sink: &mut RenderSink<'_>,
) {
    // 字段值由浏览器写回，只认本集群为同一租户签发的上传 token
    let key = token_key.clone();
    let avatar = FileUpload::make("avatar")
        .label("Avatar")
        .accept("image/*")
        .verify_token(move |token, viewer| key.open(token, viewer).is_some());
    ctx.render(
        Wizard::make("wizard").steps([
            Step::make("Profile").schema(Schema::new().component(TextInput::make("title").live())),
            Step::make("Team").schema(Schema::new().component(TextInput::make("role").live())),
        ]),
        sink,
    );
    ctx.render(
        Repeater::make("members")
            .label("Members")
            .schema(Schema::new().component(TextInput::make("email").live())),
        sink,
    );
    ctx.render(
        Select::make("status")
            .label("Status")
            .options([
                SelectOption::new("open", "Open"),
                SelectOption::new("closed", "Closed"),
            ])
            .searchable()
            .live(),
        sink,
    );
    // 非 live 字段仅在表单整批提交时传递
    ctx.render(TextInput::make("note").label("Note").value(note), sink);
    ctx.render(avatar, sink);
    ctx.render(Action::make("save").label("Save"), sink);
}

#[cfg(test)]
mod tests {
    use super::ClusterPage;
    use kxed::plugins::livecell::{LivecellRuntime, UploadTokenKey, Viewer};
    use kxed::serde_json::json;

    #[kxed::tokio::test]
    async fn only_the_form_fields_are_accepted_and_other_field_events_are_not_found() {
        let runtime = LivecellRuntime::default();
        let key = UploadTokenKey::from_secret(&[7; 32]).unwrap();
        runtime
            .page("/", move || ClusterPage::new(key.clone(), None))
            .unwrap();
        let mut page = runtime.test("/", Viewer::authenticated("7")).await.unwrap();
        for (field, value) in [
            ("field:title", "Ops"),
            ("field:role", "lead"),
            ("field:members.a.email", "a@example.com"),
        ] {
            let response = page.set(field, value).sync().await.unwrap();
            assert!(response.error.is_none(), "{field}: {:?}", response.error);
        }
        // 字段写入落地后组件的拒绝只记日志，不进响应；直接以动作调用同一个 target，组件的结论才出现在响应里。
        for (target, refused) in [
            ("field:title", false),
            ("field:members.b.email", false),
            ("field:salary", true),
            ("field:titles", true),
        ] {
            let response = page.call(target, [json!({"value": "x"})]).await.unwrap();
            let code = response.error.as_ref().map(|error| error.code.as_str());
            assert_eq!(code, refused.then_some("component_not_found"), "{target}");
        }
        page.call("noop", []).await.unwrap();
        assert!(page.response().unwrap().error.is_none());
    }
}
