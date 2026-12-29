# 接收表单上传的文件

[参考手册](README.md)

在 HTTP 路由中逐块读取 `multipart/form-data`，文件不必整个放进内存。启用 `multipart`，导入 `kxed::http::extract::{FileRule, FormPart, Multipart}`。

先确认[当前端口的请求体上限](HTTP.md#独立-http-监听)能容纳整个表单，包括文本字段和分隔符。`FileRule` 只约束各字段，无法提高请求总上限。并行上传还会占用[进程内的请求体预算](LIMITS.md#12-http长连接与网络传输)。

## 快速上手

<!-- 不编译：两处注释由应用写入自己的处理逻辑 -->
```rust,ignore
async fn upload(mut form: Multipart) -> Result<StatusCode, AppErr> {
    let rule = FileRule::new()
        .max_bytes(64 << 10)
        .max_fields(4)
        .field("avatar", FileRule::new().max_bytes(2 << 20).mime(&["image/png", "image/jpeg"]))
        .field("resume", FileRule::new().max_bytes(10 << 20).mime(&["application/pdf"]));
    while let Some(part) = form.next_part(&rule).await? {
        match part {
            FormPart::Text { name, value } => { /* 处理文本字段 */ }
            FormPart::File(mut file) => {
                while let Some(chunk) = file.chunk().await? {
                    // 写出 chunk
                }
            }
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
```

可以直接运行的版本见 [http-features 示例](../../examples/http-features/src/uploads.rs)和[上传教程](../guide/20-files-storage.md)。

外层规则使未单列的字段最多占 64 KiB，整个表单最多四项。`avatar` 最多 2 MiB，`resume` 最多 10 MiB。字段配置会替换该字段的大小和类型规则，重复配置同名字段时以最后一次为准。未单列的字段仍可出现，需要固定字段集合时在业务层按名称校验。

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
- `file.name()` 是表单字段名，`file.file_name()` 是客户端提供的文件名。存储键由服务端生成。`file.mime()` 给出检测结果，`declared_content_type()` 只反映请求声明。
- `chunk().await?` 会先返回预读的内容，然后继续读取后续分块，直到返回 `None`。`bytes().await?` 会把文件放进内存，适合已限制大小的小文件。若刚开始读取就遇到 `None`，业务仍需判断是否允许空文件。
- 另开 `object-store` 后，用 [file.store](../../crates/plugins/docs/OBJECT-STORE.md#保存上传的文件) 流式上传。断连时自动清理未完成的分片。手动读取 `chunk()` 遇到断连返回 400 `invalid_body`。此时停止读取并清理已经写出的临时数据，避免把半个文件登记为上传成功。
