# 把 Fly 表单转换为业务记录

用同一个请求提交商品标题、数量和内部状态。检查哪些字段能进入表单，哪些值由服务端决定，再看错误如何定位到具体字段。

## 创建工程

本篇使用 `FlyForm` 和 `FlyRecord`。在仓库根目录执行 `cargo xtask guide-check --only docs/guide/34-fly-records.md` 可验证当前源码。手工运行前先看[版本和依赖来源](README.md#怎么读)。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-fly-records"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["livecell-fly"] }
```

新建 `src/main.rs`。用普通 HTTP 接口预览提交结果，便于观察 Fly 处理表单和记录的过程。预览不会写入数据库。

```rust
use kxed::plugins::livecell::fly::{FlyForm, FlyRecord};
use kxed::prelude::*;
use kxed::serde_json::Value;

#[derive(FlyForm)]
struct ProductForm {
    #[fly(trim)]
    title: String,
    #[fly(rename = "qty")]
    quantity: u32,
    #[fly(default)]
    tags: Vec<String>,
    #[fly(skip)]
    approved: bool,
}

#[derive(Deserialize, FlyRecord)]
struct Product {
    #[fly(id)]
    sku: String,
    title: String,
    quantity: u32,
    approved: bool,
}

async fn preview(Json(payload): Json<Value>) -> (StatusCode, String) {
    let form = match ProductForm::from_fly_payload_errors(&payload) {
        Ok(form) => form,
        Err(errors) => {
            let mut fields: Vec<_> = errors.keys().cloned().collect();
            fields.sort();
            return (StatusCode::UNPROCESSABLE_ENTITY, fields.join(","));
        }
    };

    let record = Product {
        sku: "tea-7".into(),
        title: form.title,
        quantity: form.quantity,
        approved: form.approved,
    };
    let columns = [product_fields::TITLE, product_fields::QUANTITY];
    let row = record.project_cells(&columns);
    let text = format!(
        "{} {} tags={} approved={}",
        record.fly_id(),
        row.join(" "),
        form.tags.len(),
        record.approved,
    );
    (StatusCode::OK, text)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.post("/preview", preview);
        })
        .run()
        .await
}
```

## 验证

在工程目录运行 `cargo run`。另开终端，依次提交有效对象、缺少标题且数量为负数的对象、数组。

```bash exec
curl -sS -w ' %{http_code}\n' -H 'Content-Type: application/json' \
  -d '{"title":"  Tea  ","qty":2,"approved":true}' http://127.0.0.1:8080/preview
curl -sS -w ' %{http_code}\n' -H 'Content-Type: application/json' \
  -d '{"qty":-1}' http://127.0.0.1:8080/preview
curl -sS -w ' %{http_code}\n' -H 'Content-Type: application/json' \
  -d '[]' http://127.0.0.1:8080/preview
```

```text output
tea-7 Tea 2 tags=0 approved=false 200
qty,title 422
_form 422
```

第一行的标题已去掉首尾空格。数量从 `qty` 读取，未提交的 `tags` 使用空列表。`approved` 标记为 `skip`，即使传了 `true` 也保留布尔默认值。真实审批状态要从已授权的操作和现有记录中取得。

第二行同时报告两个字段。第三行的 JSON 格式合法，但表单需要对象，因此错误归到 `_form`。这里的 `422` 是预览函数选定的响应码。实际页面可保留每个字段的完整错误信息。

## 接入资源页

- `FlyForm` 处理字段读取和类型转换。非空标题、库存上限和审批权限仍需业务校验。
- `FlyRecord` 为记录生成主键提取、字段常量和投影方法。列顺序由 `project_cells` 的参数决定。输入与展示模型可以使用不同字段名。
- Fly 表单与动作弹窗在宽屏下默认两列（单列写 `Schema::columns(1)`），可将整页提示与多字段错误一并返回（`ResourceError::with_field_errors`）。金额与富文本字段分别按[账本的小数位](../../crates/livecell/docs/SDUI-DISPLAY.md#账本的小数位)和 HTML 字符串处理。
- 挂载可操作的列表、新建页与编辑页，见 [Fly 后台教程](../../crates/livecell/docs/FLY-GUIDE.md)。关联 SeaORM 的资源声明与派生限制见[宏手册](../../crates/macros/README.md#fly-表单记录与资源)。
