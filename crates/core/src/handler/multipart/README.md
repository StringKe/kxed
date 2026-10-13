# multipart

`Multipart` extractor（feature `multipart`）与按规则逐个读取上传文件的 `next_file`。写入对象存储见 `kxed-plugin-object-store` 的 `UploadedFile::store`。

```rust
let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(4);
while let Some(mut file) = form.next_file(&rule).await? {
    while let Some(chunk) = file.chunk().await? {
        // 写出 chunk
    }
}
```

| 规则 | 不设时 | 超出时 |
|---|---|---|
| `max_bytes(n)` 单个 part 字节数 | 只受请求体总量 `server.http.max_body_bytes` 约束 | 读到超出的那一块时 413 `file_too_large`，带 `field`、`max_bytes` |
| `max_fields(n)` part 个数，文本字段也计入 | 不限 | 413 `too_many_fields`，带 `max_fields` |
| `mime(&[..])` 允许的类型，精确值或 `image/*` | 不查类型 | 422 `validation_failed`，`fields` 里是该字段的说明 |

类型按内容前 8 KiB 用 `infer` 判定，part 头里自报的 `Content-Type` 只经 `declared_content_type()` 给出。认不出的 UTF-8 文本判为 `text/plain`，其余判为 `application/octet-stream`；SVG 与 CSV 都判为 `text/plain`，所以 `image/*` 不会放行 SVG。

没有 `filename` 的文本字段照样由 `next_file` 返回，`file_name()` 为 `None`，不查类型，用 `text()` 取值。中途断连时 `chunk()` 返回 400 `invalid_body`，调用方丢弃已写出的部分。
