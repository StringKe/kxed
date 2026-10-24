mod cdp;
mod chrome;
mod script;
#[cfg(test)]
mod tests;

use cdp::Cdp;
use chrome::Chrome;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;

/// 每个动作与断言等页面就绪、目标出现的上限；debug 构建里登录的密码哈希也要在这之内完成。
const WAIT: Duration = Duration::from_secs(20);
/// 与 gate 的 e2e 一样按英文界面断言文案。
const LANGUAGE: &str = "en-US";

/// 用真实 headless Chrome 驱动已在运行的应用（Laravel Dusk）：按看得见的文字点击、填写与断言，不提供 DOM 选择器，每步最多等 20 秒。
/// 找不到 Chrome 时 panic 而不跳过，查找顺序与 `cargo xtask doctor` 相同，`KXED_BROWSER_CHROME` 优先。
///
/// ```no_run
/// # async fn example(base_url: String) {
/// use kxed_livecell::LiveBrowser;
///
/// let mut browser = LiveBrowser::launch(base_url).await;
/// browser.visit("/login").await;
/// browser.fill("Username", "alice").await.fill("Password", "secret").await;
/// browser.click("Sign in").await.assert_path("/orders").await.assert_see("Orders").await;
/// browser.close().await;
/// # }
/// ```
pub struct LiveBrowser {
    cdp: Cdp,
    session: String,
    base: String,
    chrome: Chrome,
    /// 上一次 `click` 所在文档的 id，下一步动作在这个文档上等点击引起的跳转或 Livecell 命令结束。
    clicked: Option<String>,
    /// 点击前主 frame 开始加载的次数：之后开始的加载停下而文档没换，说明点击引起的跳转被取消了。
    starts_before_click: u64,
}

impl LiveBrowser {
    /// 启动一个独立 profile 的 Chrome，`base_url` 是应用的根地址，例如 `TestApp::url("")`；`Accept-Language` 与页面 locale 固定为 en-US。
    pub async fn launch(base_url: impl Into<String>) -> Self {
        let (chrome, endpoint) = Chrome::launch().await;
        let mut cdp = match Cdp::connect(&endpoint).await {
            Ok(cdp) => cdp,
            Err(error) => panic!("LiveBrowser: {error}; {}", chrome.log_tail()),
        };
        let blank = json!({"url": "about:blank"});
        let target = expect(cdp.call(None, "Target.createTarget", blank).await);
        let target_id = target["targetId"]
            .as_str()
            .unwrap_or_else(|| panic!("LiveBrowser: Chrome returned no target: {target}"));
        cdp.watch_frame(target_id);
        let attach = json!({"targetId": target_id, "flatten": true});
        let attached = expect(cdp.call(None, "Target.attachToTarget", attach).await);
        let session = attached["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("LiveBrowser: Chrome returned no session: {attached}"))
            .to_owned();
        expect(cdp.call(Some(&session), "Page.enable", json!({})).await);
        // Accept-Language 缺省跟系统语言（macOS 上 `--lang` 改不了它）；在页面会话上固定它与 JS 的 locale。
        let version = expect(cdp.call(None, "Browser.getVersion", json!({})).await);
        let agent = json!({"userAgent": version["userAgent"], "acceptLanguage": LANGUAGE});
        expect(
            cdp.call(Some(&session), "Network.setUserAgentOverride", agent)
                .await,
        );
        let locale = json!({"locale": LANGUAGE});
        expect(
            cdp.call(Some(&session), "Emulation.setLocaleOverride", locale)
                .await,
        );
        let tracker = json!({"source": script::TRACKER});
        expect(
            cdp.call(
                Some(&session),
                "Page.addScriptToEvaluateOnNewDocument",
                tracker,
            )
            .await,
        );
        let base = base_url.into().trim_end_matches('/').to_owned();
        Self {
            cdp,
            session,
            base,
            chrome,
            clicked: None,
            starts_before_click: 0,
        }
    }

    /// 打开 `path`（以 `/` 开头，可带查询串），等新页面加载完；Livecell 页面还要等 WebSocket 连上。
    pub async fn visit(&mut self, path: &str) -> &mut Self {
        let url = format!("{}{path}", self.base);
        let leave = script::action("leave", "", "", None);
        expect(self.cdp.evaluate(&self.session, &leave).await);
        self.clicked = None;
        let navigated = expect(
            self.cdp
                .call(Some(&self.session), "Page.navigate", json!({"url": url}))
                .await,
        );
        if let Some(error) = navigated.get("errorText").and_then(Value::as_str) {
            panic!("LiveBrowser could not open {url}: {error}");
        }
        self.poll(&format!("open {url}"), "text", "", |_| Ok(()))
            .await;
        self
    }

    /// 用鼠标点击文字、`aria-label`、`value` 或 `title` 等于 `text` 的第一个可见按钮、链接或其他可点击元素。
    /// 点击引起的整页跳转与 Livecell 命令不在这里等：下一步动作在旧文档上等它们结束，再落到新页面或更新后的当前页。
    pub async fn click(&mut self, text: &str) -> &mut Self {
        let what = format!("click {text:?}");
        let (x, y, document) = self
            .poll(&what, "click", text, |reply| {
                match (
                    reply["x"].as_f64(),
                    reply["y"].as_f64(),
                    reply["document"].as_str(),
                ) {
                    (Some(x), Some(y), Some(document)) => Ok((x, y, document.to_owned())),
                    _ => Err(format!("unexpected reply {reply}")),
                }
            })
            .await;
        self.starts_before_click = self.cdp.frame().starts;
        let point =
            |kind: &str| json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1});
        for event in [
            json!({"type": "mouseMoved", "x": x, "y": y}),
            point("mousePressed"),
            point("mouseReleased"),
        ] {
            expect(
                self.cdp
                    .call(Some(&self.session), "Input.dispatchMouseEvent", event)
                    .await,
            );
        }
        // 跳转已开始时旧文档随后销毁，求值失败不影响结论。
        let _ = self.cdp.evaluate(&self.session, script::YIELD).await;
        self.clicked = Some(document);
        self
    }

    /// 把 `value` 填进标签文字等于 `label` 的输入框、文本框或下拉框（下拉框按选项的值或文字选），并触发 `input` 与 `change`。
    /// 标签取 `<label>` 的文字（末尾的必填星号不计）、`aria-label` 或 `aria-labelledby` 指向的文字。
    pub async fn fill(&mut self, label: &str, value: &str) -> &mut Self {
        let what = format!("fill the field labelled {label:?}");
        let expression = script::action("fill", label, value, self.clicked.as_deref());
        self.poll_expression(&what, &expression, |_| Ok(())).await;
        self
    }

    /// 页面上的可见文字（空白折叠后）包含 `text`。
    pub async fn assert_see(&mut self, text: &str) -> &mut Self {
        let what = format!("see {text:?}");
        let wanted = normalize(text);
        self.poll(&what, "text", "", |reply| {
            check(reply, |page| page.contains(&wanted))
        })
        .await;
        self
    }

    /// 页面上的可见文字不包含 `text`，在期限内等它消失。
    pub async fn assert_dont_see(&mut self, text: &str) -> &mut Self {
        let what = format!("stop seeing {text:?}");
        let unwanted = normalize(text);
        self.poll(&what, "text", "", |reply| {
            check(reply, |page| !page.contains(&unwanted))
        })
        .await;
        self
    }

    /// 当前地址的路径部分等于 `path`，在期限内等跳转完成。
    pub async fn assert_path(&mut self, path: &str) -> &mut Self {
        let what = format!("arrive at {path}");
        self.poll(&what, "text", "", |reply| match reply["path"].as_str() {
            Some(current) if current == path => Ok(()),
            current => Err(format!("the path is {current:?}")),
        })
        .await;
        self
    }

    /// 关闭浏览器并等进程退出；不调用时由 drop 强制结束进程，临时 profile 目录同样删除。
    pub async fn close(mut self) {
        let _closing = self.cdp.call(None, "Browser.close", json!({})).await;
        self.chrome.wait_exit().await;
    }

    async fn poll<T>(
        &mut self,
        what: &str,
        op: &str,
        target: &str,
        accept: impl FnMut(&Value) -> Result<T, String>,
    ) -> T {
        let expression = script::action(op, target, "", self.clicked.as_deref());
        self.poll_expression(what, &expression, accept).await
    }

    /// 导航途中求值失败（执行上下文被销毁）与 `{pending}` 都重试，`{error}` 立即 panic。
    async fn poll_expression<T>(
        &mut self,
        what: &str,
        expression: &str,
        mut accept: impl FnMut(&Value) -> Result<T, String>,
    ) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            let last = match self.cdp.evaluate(&self.session, expression).await {
                Ok(reply) if reply.get("error").is_some() => {
                    panic!("LiveBrowser could not {what}: {}", reply["error"])
                }
                Ok(reply) if self.navigation_cancelled(&reply) => {
                    let stay = script::action(
                        "stay",
                        reply["leaving"].as_str().unwrap_or_default(),
                        "",
                        None,
                    );
                    let _ = self.cdp.evaluate(&self.session, &stay).await;
                    "the navigation started by the click was cancelled".to_owned()
                }
                Ok(reply) if reply.get("pending").is_some() => reply["pending"].to_string(),
                Ok(reply) => match accept(&reply) {
                    Ok(done) => {
                        self.clicked = None;
                        return done;
                    }
                    Err(reason) => reason,
                },
                Err(error) => error,
            };
            if Instant::now() >= deadline {
                panic!("LiveBrowser could not {what} within {WAIT:?}: {last}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// 点击所在的文档已派发 `beforeunload`，点击之后开始的加载又已停下：跳转被取消，文档留在原页。
    fn navigation_cancelled(&self, reply: &Value) -> bool {
        let frame = self.cdp.frame();
        self.clicked.is_some()
            && reply["leaving"].as_str() == self.clicked.as_deref()
            && frame.starts > self.starts_before_click
            && !frame.loading
    }
}

fn check(reply: &Value, accept: impl Fn(&str) -> bool) -> Result<(), String> {
    let page = reply["text"].as_str().unwrap_or_default();
    if accept(page) {
        return Ok(());
    }
    let shown: String = page.chars().take(2000).collect();
    Err(format!("the page at {} shows: {shown}", reply["path"]))
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn expect(result: Result<Value, String>) -> Value {
    result.unwrap_or_else(|error| panic!("LiveBrowser: {error}"))
}
