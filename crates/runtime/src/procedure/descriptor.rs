use super::governance::ProcedureGovernance;
use kxed_core::http::Method;
use kxed_core::{AppCtx, AppErr};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::any::Any;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcedureKind {
    Query,
    Mutation,
    Subscription,
}

impl ProcedureKind {
    /// 与 serde 输出相同的小写名，SSE 响应头 `X-Kxed-Kind` 用它。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Mutation => "mutation",
            Self::Subscription => "subscription",
        }
    }
}

/// procedure 可选绑定的 REST HTTP 方法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    pub const fn as_openapi_key(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Post => "post",
            Self::Put => "put",
            Self::Patch => "patch",
            Self::Delete => "delete",
        }
    }

    pub const fn into_http(self) -> Method {
        match self {
            Self::Get => Method::GET,
            Self::Post => Method::POST,
            Self::Put => Method::PUT,
            Self::Patch => Method::PATCH,
            Self::Delete => Method::DELETE,
        }
    }

    pub fn from_http(method: &Method) -> Option<Self> {
        match *method {
            Method::GET | Method::HEAD => Some(Self::Get),
            Method::POST => Some(Self::Post),
            Method::PUT => Some(Self::Put),
            Method::PATCH => Some(Self::Patch),
            Method::DELETE => Some(Self::Delete),
            _ => None,
        }
    }
}

/// procedure 上声明的语义化 HTTP 路由，与 `/_rpc/{name}` 共用同一条 `execute` 流水线。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HttpRoute {
    pub method: HttpMethod,
    pub path: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

/// 函数体在哪个进程执行：缺省是接收调用的进程。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Local,
    Dispatch,
    Task,
    Resident,
}

/// 流的交付语义：缺省 `ordered` 不丢不重、跟不上时以 `topic_lagged` 结束；`lossy` 允许丢帧，可供支持流推送的不可靠传输承载；`reliable` 每帧带序号、断线按序号续订，要求传输能续订。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    #[default]
    Ordered,
    Lossy,
    Reliable,
}

/// 入口授权：每组任一命中即通过，组与组之间全部要满足。值不进对外描述。
#[derive(Clone, Copy, Debug, Default)]
pub struct Access {
    pub roles: &'static [&'static [&'static str]],
    pub permissions: &'static [&'static [&'static str]],
    pub can: &'static [&'static [&'static str]],
}

impl Access {
    pub const NONE: Self = Self {
        roles: &[],
        permissions: &[],
        can: &[],
    };

    pub fn needs_grants(&self) -> bool {
        !self.roles.is_empty() || !self.permissions.is_empty()
    }
}

/// 按名字查找的入口层，如 `rate_limit`；`argument` 是属性里写的值，由登记该名字的 layer 解释。
#[derive(Clone, Copy)]
pub struct LayerUse {
    pub name: &'static str,
    pub argument: fn() -> &'static (dyn Any + Send + Sync),
}

impl std::fmt::Debug for LayerUse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LayerUse")
            .field("name", &self.name)
            .finish()
    }
}

/// 订阅事件的类型名；`emits` 属性没写时取流元素类型的 `ToSchema` 名。
pub type EventName = fn() -> std::borrow::Cow<'static, str>;

/// `emits` 与订阅元素类型的默认事件名都经这里，客户端与发布方因此看到同一个名字。
pub fn event_name_of<T: ToSchema>() -> std::borrow::Cow<'static, str> {
    T::name()
}

/// `#[subscription(topic = "..")]` 声明的事件：名字只从类型得到，topic 模板的占位由 input 的同名字段填。
#[derive(Clone, Copy)]
pub struct EventRegistration {
    pub name: EventName,
    pub topic: &'static str,
    /// 订阅侧的交付语义；`reliable` 时发布前经 `ReliablePush` 分配序号并落保留日志。
    pub delivery: Delivery,
}

impl std::fmt::Debug for EventRegistration {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EventRegistration")
            .field("name", &(self.name)())
            .field("topic", &self.topic)
            .finish()
    }
}

/// 订阅快照的读取：在订阅建立之后调用，结果作为流的第一帧，重连时重跑。
pub type SnapshotRead =
    fn(AppCtx) -> futures_util::future::BoxFuture<'static, Result<Value, AppErr>>;

/// 一个 procedure 的全部声明；`access` 只在服务端使用，[`ProcedureDescriptor::public_view`] 不含它。
#[derive(Debug)]
pub struct ProcedureDescriptor {
    pub name: &'static str,
    pub kind: ProcedureKind,
    pub http: Option<HttpRoute>,
    pub stream: bool,
    pub bind: bool,
    pub internal: bool,
    pub public: bool,
    pub position: Position,
    pub description: &'static str,
    pub source: &'static str,
    pub input: fn() -> Value,
    pub output: fn() -> Value,
    /// 带 `Found` 又带 input 时 input 自身的 schema，启动期据此拒绝与绑定键同名的 `id` 字段。
    pub fields: Option<fn() -> Value>,
    pub access: Access,
    pub layers: &'static [LayerUse],
    /// 可安全重发：query 恒为真，mutation 由 `idempotent` 属性声明。
    pub idempotent: bool,
    pub recent_auth: Option<std::time::Duration>,
    /// `errors = [..]` 声明的业务错误码。
    pub errors: &'static [super::ErrorCode],
    pub delivery: Delivery,
    /// 订阅推送的事件声明；`#[event]` 只做服务端领域事件，不走这里。
    pub event: Option<EventRegistration>,
    /// 订阅带 `snapshot` 子句：建立后先发一帧快照。
    pub snapshot: Option<SnapshotRead>,
    /// 治理元数据：分组、风险档位与 `dry_run` 支持标记。
    pub governance: ProcedureGovernance,
}

impl ProcedureDescriptor {
    /// 对外描述：不含 role、permission、can 的值；入口层只给出它登记的公开说明，如限流额度。
    pub fn public_view(&self, layers: Option<&super::ProcedureLayers>) -> Value {
        let limits: serde_json::Map<String, Value> = self
            .layers
            .iter()
            .filter_map(|used| {
                let layer = layers?.get(used.name)?;
                Some((used.name.to_owned(), layer.describe((used.argument)())?))
            })
            .collect();
        serde_json::json!({
            "idempotent": self.idempotent,
            "delivery": self.delivery,
            "http": self.http,
            "events": self.event.map(|event| serde_json::json!({
                "name": (event.name)(),
                "topic": event.topic,
                "snapshot": self.snapshot.is_some(),
            })),
            "recent_auth": self.recent_auth.map(|age| age.as_secs()),
            "errors": self.errors.iter().map(|code| code.code).collect::<Vec<_>>(),
            "limits": limits,
            "name": self.name,
            "kind": self.kind,
            "stream": self.stream,
            "bind": self.bind,
            "public": self.public,
            "position": self.position,
            "description": self.description,
            "governance": self.governance,
            "input": (self.input)(),
            "output": (self.output)(),
        })
    }
}

/// `{ "schema": 根 schema, "components": { 名字: schema } }`；adapter 与 TS 生成器只读这份 JSON。
pub fn schema_of<T: ToSchema>() -> Value {
    let mut components = Vec::new();
    T::schemas(&mut components);
    let components: Map<String, Value> = components
        .into_iter()
        .map(|(name, schema)| (name, to_json(&schema)))
        .collect();
    serde_json::json!({ "schema": to_json(&T::schema()), "components": components })
}

/// 一个类型与它引用的命名类型：`(名字, schema)` 列表。
#[doc(hidden)]
pub type Components = Vec<(String, Value)>;

/// 一个类型自身与它引用的命名类型，`#[query]` 等宏用它补登记签名里的泛型参数。
#[doc(hidden)]
pub fn component<T: ToSchema>() -> Components {
    let mut components = Vec::new();
    T::schemas(&mut components);
    let mut entries: Vec<(String, Value)> = components
        .into_iter()
        .map(|(name, schema)| (name, to_json(&schema)))
        .collect();
    entries.push((T::name().into_owned(), to_json(&T::schema())));
    entries
}

/// utoipa 6 的泛型类型引用类型参数却不登记它；把签名里出现的类型参数补进 components，已有的条目不覆盖。
#[doc(hidden)]
pub fn with_generics(mut document: Value, generics: &[fn() -> Components]) -> Value {
    if let Some(components) = document
        .get_mut("components")
        .and_then(Value::as_object_mut)
    {
        for entry in generics {
            for (name, schema) in entry() {
                components.entry(name).or_insert(schema);
            }
        }
    }
    document
}

/// 结构体与 enum 的根 schema 移进 components 并改成 `$ref`，客户端生成器据此产出 `CreateOrder` 这样的具名类型；标量根保持内联。
#[doc(hidden)]
pub fn name_root<T: ToSchema>(mut document: Value) -> Value {
    let composite = document
        .get("schema")
        .and_then(Value::as_object)
        .is_some_and(|schema| {
            ["properties", "oneOf", "anyOf", "allOf", "enum"]
                .iter()
                .any(|key| schema.contains_key(*key))
        });
    let name = T::name();
    if !composite || name.is_empty() {
        return document;
    }
    let reference = serde_json::json!({ "$ref": format!("#/components/schemas/{name}") });
    let root = document
        .get_mut("schema")
        .map(|schema| std::mem::replace(schema, reference))
        .unwrap_or(Value::Null);
    if let Some(components) = document
        .get_mut("components")
        .and_then(Value::as_object_mut)
    {
        components.entry(name.into_owned()).or_insert(root);
    }
    document
}

fn to_json(schema: &impl Serialize) -> Value {
    serde_json::to_value(schema).unwrap_or(Value::Null)
}
