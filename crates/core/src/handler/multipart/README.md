# Multipart 流式文件上传

在 HTTP 路由中逐块读取 `multipart/form-data`。启用 `multipart`，导入 `kxed::http::extract::{FileRule, FormPart, Multipart}`。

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

## 写入对象存储

- 有 `filename` 的字段解析为文件。其余字段按 UTF-8 读取，解码失败返回 400 `invalid_multipart`。
- `mime` 检查文件前 8 KiB 的内容。客户端声明的类型只供参考。HTML、XML 和没有声明的 SVG 不会匹配 `image/*`。
- 另开 `object-store` 后，用 [file.store](../../../../plugins/docs/OBJECT-STORE.md#保存上传的文件) 流式上传。断连时自动清理未完成的分片。手动读取 `chunk()` 遇到断连返回 400 `invalid_body`。
