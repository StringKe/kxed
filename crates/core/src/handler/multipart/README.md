# Multipart 流式文件上传

`Multipart` 提取器用于原生 HTTP 路由按流式分块读取 `multipart/form-data` 表单与大文件，支持按字段独立限制字节数、字段总数与真实文件魔数类型。在 `kxed` 主包中启用 `multipart` feature 后，直接从 `kxed::http::extract::{FileRule, FormPart, Multipart}` 导入使用。

## 快速上手

```rust
let rule = FileRule::new()
    .max_bytes(64 << 10)
    .max_fields(4)
    .field("avatar", FileRule::new().max_bytes(2 << 20).mime(&["image/png", "image/jpeg"]))
    .field("resume", FileRule::new().max_bytes(10 << 20).mime(&["application/pdf"]));
while let Some(part) = form.next_part(&rule).await? {
    match part {
        FormPart::Text { name, value } => { /* 表单文本字段 */ }
        FormPart::File(mut file) => {
            while let Some(chunk) = file.chunk().await? {
                // 写出 chunk
            }
        }
    }
}
```

## 校验规则速查表

| `FileRule` 方法 | 未设置时的默认行为 | 超限或违规时的错误响应 |
| --- | --- | --- |
| `max_bytes(n)` | 仅受整包上限 `server.http.max_body_bytes` 约束 | 读到超限分块立即回 413 `file_too_large`（附 `field`、`max_bytes`） |
| `max_fields(n)` | 不限制字段个数 | 超出总字段数（含文本与文件）回 413 `too_many_fields`（附 `max_fields`） |
| `mime(&[..])` | 不校验 MIME 类型 | 魔数不匹配回 422 `validation_failed`（规则码 `file_type`，附 `mime`、`allowed`；启用 `I18nPlugin` 时按 `validation-file-type` 翻译） |
| `field(name, rule)` | 回退使用外层 `max_bytes` 与 `mime` | 按该字段专属的大小上限与 MIME 白名单独立判定（子规则内的 `max_fields` 不生效） |

## 安全边界与对象存储转存

- **文件与文本严格分流**：仅当 part 头部携带 `filename` 时才解析为 `FormPart::File`，否则进入 `FormPart::Text`（非 UTF-8 字节回 400 `invalid_multipart`）。
- **前 8 KiB 魔数嗅探防伪造**：`mime` 白名单通过 `detect_mime` 检查文件内容前 8 KiB 魔数（客户端自报的 `Content-Type` 仅供 `declared_content_type()` 参考）。HTML 与 XML 分别识别为 `text/html`、`text/xml`，无声明 SVG 识别为 `text/plain`，因此 `image/*` 绝不会放行可执行脚本的 SVG 文件。
- **对象存储直写与异常清理**：同时启用 `kxed-plugins` 的 `object-store-multipart` 特性（或主包 `kxed` 的 `object-store` + `multipart`）后，可直接调用 `file.store(&stores, &path)` 流式上传并在中途断连时自动清理未完成分片（见 [object-store README](../../../../plugins/docs/OBJECT-STORE.md#保存上传的文件)）；手动调 `chunk()` 遇连接中断返回 400 `invalid_body`。模糊测试目标 `http_multipart` 持续验证任意字节流解析安全性。
