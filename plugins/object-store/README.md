# kxed-plugin-object-store

`kxed-plugin-object-store` 是官方对象存储 plugin：按 `object_store.s3.*` 连接 AWS S3、MinIO、R2、RustFS 等存储，或按 `object_store.local.root` 把对象存到本机目录，start 时把 `ObjectStoreClient` 放进 AppState，每个请求都有超时上限。本机开发与测试的写法见[本机目录与内存存储](#本机目录与内存存储)。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-object-store = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用可以直接把 `ObjectStorePlugin::new()` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `object-store` feature 后使用 `kxed::plugins::object_store`。`livecell-object-store` feature 隐含 `object-store`，让 Livecell 上传复用同一连接，见 [Livecell plugin](../livecell/plugin/README.md)。

S3 客户端在默认开启的 `s3` feature 里。关掉默认 feature 后只剩本机目录、内存存储与 `ObjectStoreClient::new`，没写 `object_store.local.*` 的 `ObjectStorePlugin::new()` 在 `config check` 预检与 build 里同样失败。

## 用法

handler 引入 `AppCtxObjectStore` 后调用 `ctx.object_store()` 取 `ObjectStoreClient`，再用 `get`、`put`、`delete` 读写，`head` 取元数据，`get_range` 读一段字节，`exists` 判断对象是否存在，`list` 按页列出前缀下的对象，`copy`、`rename` 复制与移动对象，`variant` 为图片生成缩略图（见[图片变体](#图片变体)）；未注册 plugin 时返回 500，code `state_not_registered`。另配的存储用 `ctx.object_store_of(name)` 取，见[具名存储](#具名存储)。对象 key 写成 `ObjectPath::from("avatars/42")`，按 `/` 分段，`.` 与 `..` 段被编码成普通名字。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectPath};

async fn avatar(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_store()?.get(&ObjectPath::from("avatars/ada.png")).await?;
    Ok(bytes.to_vec())
}
```

`get` 与 `put` 把整个对象放在内存里，一次请求要在 `object_store.s3.timeout` 内传完，适合头像、附件这类小对象。S3 客户端的超时覆盖一次请求从连接到读完 body，所以大对象按下面的方式处理。

`exists(path)` 对不存在的对象返回 `Ok(false)`，超时与存储错误仍返回 `Err`，不当作不存在。`copy(from, to)` 与 `rename(from, to)` 覆盖已有的 `to`，源不存在时返回 404 `object_store_not_found`，各受一次 `timeout` 约束。本机目录的 `rename` 是一次原子改名；S3 与内存存储先复制再删源，中途失败或超时后源与目标可能都在。S3 单次复制的对象上限是 5 GiB。

### 列举

`list(prefix, after, limit)` 递归列出 `prefix`（`None` 为全部）下 key 排在 `after` 之后的对象，按 key 字典序返回一页 `ObjectPage { objects, next }`，与 Task 死信分页同形：第一页 `after` 传 `None`，后续页传上一页的 `next`，`next` 为 `None` 时已列完。前缀按路径段匹配（`reports` 不匹配 `reportsx/a.csv`）。`limit` 截到 `1..=MAX_LIST_PAGE`（1000），整页受一次 `timeout` 约束。

```rust
use kxed_plugin_object_store::{ObjectPath, ObjectStoreError, ObjectStoreClient};

async fn report_keys(stores: &ObjectStoreClient) -> Result<Vec<String>, ObjectStoreError> {
    let prefix = ObjectPath::from("reports");
    let (mut keys, mut after) = (Vec::new(), None);
    loop {
        let page = stores.list(Some(&prefix), after.as_ref(), 100).await?;
        keys.extend(page.objects.iter().map(|meta| meta.location.to_string()));
        match page.next {
            Some(next) => after = Some(next),
            None => return Ok(keys),
        }
    }
}
```

S3、内存存储与本机目录都按 key 顺序列举，读够一页即停。本机目录按整串 key 的字典序深度优先遍历：每进入一个目录读一次它的全部条目并排序，整个排在 `after` 之前的子目录不进入，本页对象的元数据在遍历时一并读出，不再逐个 `head`；一页的耗时随所经目录的条目数增长，与前缀下的对象总数无关，单个目录放几十万个文件时每页都要读一遍这个目录，按日期或 id 前缀分层的 key 不受影响。一页超时或调用方放弃等待后，后台的目录遍历在下一个条目处停下，不继续占用 blocking 线程。`ObjectStoreClient::new` 接入的存储不保证列举顺序，每页都要列完整个前缀再取最小的 `limit` 个，内存以一页为上限，耗时随前缀下的对象数增长，对象多到一页列不完时每页都以 `TimedOut` 失败。

### 下载与内联显示

`download(path, filename, &headers)` 返回可以直接作为 handler 返回值的响应，`headers` 是请求头（handler 参数写 `headers: HeaderMap`）：`Content-Type: application/octet-stream`、`X-Content-Type-Options: nosniff`、`Content-Security-Policy: sandbox`、`Accept-Ranges: bytes`、`ETag`，以及带 ASCII `filename` 与 UTF-8 `filename*` 的 `Content-Disposition: attachment`。内容按 `reader` 分段读出并逐段写出，规则见[分段读写](#分段读写)；每段单独受 `timeout` 约束，一个响应驻留的内存至多两段（当前段与预取段，16 MiB），合计不超过读缓冲额度（`object_store.read_buffer_bytes`，缺省 256 MiB，见[分段读写](#分段读写)）。下载按一个完整段准入：发响应头之前取一段上限（8 MiB，对象剩余更少时按剩余）的额度，拿不到时返回 503 `object_store_busy`，不发出响应头。下载持续期间一直占用一个 `server.http.max_in_flight` 名额，这个名额与普通 API 请求共用，大文件与多人同时观看的音视频优先用 [`signed_url`](#签名-url) 让浏览器直连存储。对象不存在时 `?` 转成 404 `object_store_not_found`。响应头发出之后某一段读取失败时连接中断，客户端拿到的长度不足 `Content-Length`。

| 请求头 | 响应 |
| --- | --- |
| 没有 `Range` | 200，整个对象 |
| 单段 `Range: bytes=a-b`、`bytes=a-` 或 `bytes=-n` | 206，`Content-Range: bytes a-b/size`，区间截到对象末尾，`-n` 超过对象大小时给整个对象 |
| 起点不小于对象大小 | 416，`Content-Range: bytes */size`，空 body |
| 多段、语法不合法（含末位小于起点），或 `If-Range` 与本次 ETag 不同 | 忽略 `Range`，200 整个对象 |

```rust
use axum::http::HeaderMap;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectPath};

async fn invoice(ctx: AppCtx, headers: HeaderMap) -> Result<axum::response::Response, AppErr> {
    let stores = ctx.object_store()?;
    let path = ObjectPath::from("invoices/2026-10.pdf");
    Ok(stores.download(&path, "发票 2026-10.pdf", &headers).await?)
}
```

文件名只用于展示，对象 key 由服务端生成。

`inline(path, content_type, &headers)` 让浏览器在页面里直接显示：`content_type` 是 `image/png`、`image/jpeg`、`image/gif`、`image/webp`、`image/avif`、`application/pdf`、`audio/mpeg`、`audio/ogg`、`audio/wav`、`audio/x-wav`、`audio/webm`、`video/mp4`、`video/webm`、`video/ogg` 之一时（比较时忽略 `;` 之后的参数与大小写）按它下发并带 `Content-Disposition: inline`；其余类型（含 `text/html`、SVG、`text/xml` 与 `text/plain`；按内容判定时不带 XML 声明的 SVG 是 `text/plain`，以 `<?xml` 开头的是 `text/xml`）退回 `application/octet-stream` 加 `attachment`。`content_type` 用上传时按内容判定、随 key 落库的 `StoredFile::mime`，不用浏览器声明的值。`nosniff`、`Range` 与错误同 `download`，视频拖动进度条与断点续传都走单段 `Range`。

两个方法的响应都带 `Content-Security-Policy: sandbox`：浏览器把响应当文档打开时，文档落在不透明的源里，读不到应用源的 cookie 与存储，也不能提交表单或运行脚本，这是白名单与 `nosniff` 之外的一层；图片、`<video>` 与 `<audio>` 的显示不受影响，装了 SecurityPlugin 时它保留响应自带的这条 CSP。带 `sandbox` 的 PDF 在顶层、`<iframe>` 与 `<embed>` 里都照常渲染（Chrome 155 实测）。

### 公开与私有对象

公开与私有对象用 key 前缀或[具名存储](#具名存储)区分，例如 `public/avatars/42` 与 `private/invoices/2026-10.pdf`：公开对象由不检查身份的路由经 `inline` 或 `download` 下发；私有对象的路由先做授权，再 `download`，或用下面的 `signed_url` 签一个短时 URL 让浏览器直连存储。

### 具名存储

缺省存储之外的存储写成具名 disk：`object_store.disks.<name>.*` 与缺省存储同一组键，`s3.*` 连 S3 兼容存储，`local.root` 用本机目录，两段只写一段；另有 `prefix` 把这个 disk 的 key 都放到前缀之下，多个 disk 可以共用一个 bucket 或目录，`read_only = true` 让它只能读。名字只用 `a-z`、`0-9` 与 `_`。handler 用 `ctx.object_store_of("archive")?` 取，返回的句柄与 `ctx.object_store()?` 同一类型、同一组方法；配置里没有这个名字时返回 500，code `state_not_registered`。

```toml
# config/object_store.toml
[s3]
bucket = "media"

[disks.archive]
prefix = "archive"
read_only = true

[disks.archive.s3]
bucket = "media"

[disks.exports.local]
root = "storage/exports"
```

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectPath};

async fn archived(ctx: AppCtx) -> Result<Vec<u8>, AppErr> {
    let bytes = ctx.object_store_of("archive")?.get(&ObjectPath::from("2025/ledger.csv")).await?;
    Ok(bytes.to_vec())
}
```

`object_store.default = "<name>"` 让 `ctx.object_store()?` 改取这个 disk，`object_store.s3` 与 `object_store.local` 不再读取，同时写了时 `config check` 预检与启动都失败；不写时缺省存储照旧按这两段建。只读 disk 上的 `put`、`delete`、`copy`、`rename`、`writer`、`writer_bounded`、`FilePart::store`，以及经 `store()` 直接写底层存储，都返回 `ObjectStoreError::ReadOnly`（500 `object_store_write_forbidden`）；它的签名器只签 `GET` 与 `HEAD`，`signed_url` 与经 `signer()` 直接签写入方法同样被拒。只读的本机 disk 在 start 时不建目录，`local.root` 不存在时启动以配置错误失败。

`prefix` 只是 key 的前缀，不是隔离边界：两个 disk 指向同一个 bucket 或目录、一个的前缀是另一个的前缀（例如 `archive` 与 `archive/2026`，或一个不带前缀）时，前缀短的那个能读写、删除另一个的全部对象。要互相隔离就各用一个 bucket 或目录，只读给别处读的那一份设 `read_only = true`。

全部 disk 在 start 里与缺省存储一起打开，打开后才一起发布；任一个打不开（例如 `local.root` 是已有的普通文件）时启动以配置错误失败，已打开的都不发布。ready 时对每个 disk 各做一次根目录列举。名字不合规则、一个 disk 两段都写或都没写、`prefix` 含空段或 `.`、`..`、`object_store.default` 指向没有配置的 disk，预检与启动都报同一条配置错误。`ObjectStorePlugin::memory()` 不读 disk 的 `s3` 与 `local`，每个 disk 各用一份进程内存储，互相看不到对方的对象；`with_stores(stores)` 只替换缺省存储，disk 照样按配置打开，与 `object_store.default` 同用时失败。读写缓冲额度由缺省存储与全部 disk 共用一份。disk 的 `s3.access_key_id` 与 `s3.secret_access_key` 登记为 secret，`config show` 显示 `<redacted>`，与 `object_store.s3` 的凭据一样不进报错与 Debug 输出；其余键照常显示。

### 镜像

具名 disk 写 `mirror_to = "<other>"`，让写入同时落到另一个 disk，对应 Rails Active Storage 的 mirror。`put`、`delete`、`copy`、`rename`、`writer`、`writer_bounded` 与 `FilePart::store` 先写本 disk（主存储），成功后再同步写 `<other>`（镜像）；读（`get`、`head`、`list`、`reader`、`download`、`signed_url` 等）只走主存储，镜像里单独写的对象主存储看不到。`object_store.default` 指向带镜像的 disk 时，`ctx.object_store()?` 同样镜像。

```toml
[disks.media.s3]
bucket = "media"

[disks.media]
mirror_to = "media_backup"
mirror_policy = "fail"

[disks.media_backup.s3]
bucket = "media-backup"
```

镜像写的方式：`put` 第一次尝试把同一份内容再写一次，重试时复制主存储的当前内容（见下文）；`copy` 与分片上传的 `finish` 在主存储完成后把主存储里的对象复制到镜像（8 MiB 以内整个读出再 `put`，更大的按段流式写，内存与普通分片上传相同），镜像不需要先有源 key；`rename` 在镜像里写入新 key 并删除旧 key；`delete` 在镜像里删除同名对象，镜像里本来就没有时按已删除处理。

主存储失败时直接返回错误，不碰镜像；例外是 `delete` 在主存储返回 NotFound 时仍删镜像里的同名对象，再返回 NotFound。主存储成功而镜像失败时，主存储的写入保留、不回滚，按 `mirror_policy`：

| `mirror_policy` | 调用方得到 | 镜像 |
| --- | --- | --- |
| `fail`（缺省） | `ObjectStoreError::Mirror { disk, source }`，响应 500 `object_store_mirror_failed`（`Settled`），`disk` 是配了 `mirror_to` 的 disk 名 | 缺这次写入 |
| `warn` | 成功，只写一条 warn | 缺这次写入 |

镜像写入在这次调用内有界重试：

- 何时重试：镜像暂不可用（超时、5xx、连接失败、读缓冲额度等不到）或镜像上大对象的分片合并结局未知（`CommitUnknown`）时再试 3 次，间隔 100ms、200ms、400ms；镜像上的写入是幂等覆盖，合并可能已生效也照样重写。其余错误不重试。重试期间镜像恢复时调用方得到成功，镜像与主存储一致，不计失败。
- 写什么：`put` 第一次尝试写本次的内容，重试时改为复制主存储里这个 key 的当前内容，重试期间被更新的写入覆盖时镜像得到较新的值；主存储里已没有这个 key 时按完成处理，由删除它的调用负责镜像。`copy`、`rename` 与分片上传每次尝试都复制主存储的当前内容。复制在读主存储与写镜像之间仍有一次请求往返，其间同一个 key 的另一次写入可能被写回旧值，同一个 key 不要并发写。
- 等多久：镜像上的每个请求受镜像 disk 的 `timeout` 与 S3 客户端自带的重试约束，读主存储受主存储 disk 的 `timeout` 约束。镜像挂起时 `put` 的第一次尝试多等一个镜像 `timeout`；每次重试与复制尝试先读主存储，8 MiB 以内是 `head`、取读缓冲额度与读出三步，各受一次主存储 `timeout`；更大的对象按段读写，每段各受一次 `timeout`，总等待随对象大小增长，没有固定上限。
- 失败后：重试用尽才算镜像失败，两种策略都使 `kxed_object_store_mirror_failure_total{disk}` 加 1，每次调用至多计 1。没有后台补写：失败后镜像与主存储不一致，直到下一次成功写入同一个 key。

`fail` 下重试 `put`、`copy` 会再写一次主存储并再试镜像；重试 `delete` 时主存储里已经没有这个对象，照样删镜像里的残留副本，镜像仍删不掉时返回 `Mirror` 而不是 NotFound，`Attachment::delete` 这类把 NotFound 当成功的调用方因此不会把残留当作已删除；`variant` 写镜像失败时删掉主存储上刚生成的变体再返回 `Mirror`，下次调用重新生成，不会因主存储已有变体而跳过镜像；`rename` 镜像失败时主存储已经改名，镜像里可能留着旧 key，重试会因源不存在而失败，要补镜像就对新 key 再 `put`，旧 key 对镜像 disk 直接 `delete`。`warn` 下镜像缺失只能靠计数发现，要补齐就重写对象或用存储服务自带的复制。

`mirror_to` 的目标必须是已配置的另一个 disk，可写（不是 `read_only`），自己不再写 `mirror_to`，镜像不串联；带 `mirror_to` 的 disk 本身不能是 `read_only`。`mirror_policy` 只在写了 `mirror_to` 时可写。这些规则在预检与 start 报同一条配置错误。经 `store()` 或 `signer()` 直接写底层存储、客户端直传的签名 `PUT` URL 都不经过镜像；复制到镜像时（`copy`、`rename`、分片上传完成后）先按对象大小取读缓冲额度再读，与其他请求共用同一份，额度在 `timeout` 内等不到按 `Busy` 处理。`mirrored_store()` 返回写入经镜像的底层存储，给只收 `Arc<dyn ObjectStore>` 的调用方用（Livecell 上传处理器即如此），不支持分片上传，删除与 `delete` 同样在主存储 NotFound 时补删镜像；`fail` 下镜像失败以 `object_store::Error::Generic` 返回，`source` 可 downcast 为 `ObjectStoreError::Mirror`，与真正的存储暂不可用区分。Livecell 上传据此把镜像失败回成终局的 500（浏览器不重发），并删掉主存储上刚写的对象，直传回报还删掉暂存对象；`store()` 仍是不经镜像的底层存储。

### 签名 URL

`signed_url(method, path, expires_in)` 签出限时 URL，浏览器或下游服务在有效期内直接向存储发请求，内容不经过本进程，也不受 `timeout` 约束。`Method::GET` 用于下载，`Method::PUT` 让客户端直传。`ObjectStorePlugin::new()` 建的 S3 句柄能签名；`ObjectStoreClient::new` 接入的自建存储没有签名器，除非再调用 `with_signer`，否则返回 `ObjectStoreError::Unsigned`（500 `object_store_failed`）。URL 本身就是授权，持有者在有效期内都能用，有效期按一次下载所需设短，S3 上限是 7 天。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::object_store::signer::Method;
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectPath};
use std::time::Duration;

async fn export_link(ctx: AppCtx) -> Result<String, AppErr> {
    let path = ObjectPath::from("exports/2026-10.csv");
    let stores = ctx.object_store()?;
    let url = stores.signed_url(Method::GET, &path, Duration::from_secs(600)).await?;
    Ok(url.to_string())
}
```

### 分段读写

`reader(path)` 先取元数据，之后每段是一个 range 请求：剩余不超过一段上限（默认 8 MiB）时一次读完，所以 8 MiB 以内的对象只有 1 次 GET；更大的对象首段 256 KiB，客户端不用等一整段读完就收到首字节，之后逐段翻倍到上限，例如 20 MiB 是 7 次 GET。`with_chunk_size` 调整这个上限，上限小于 256 KiB 时每段都是上限。`next_chunk()` 交出一段时已经发出下一段的请求，往返时间与调用方处理这一段重叠，丢弃 reader 时取消这个请求。每段单独受 `timeout` 约束，内存占用至多两段。每段请求都带打开时的 ETag，对象在读的途中被改写时返回 `Precondition` 错误，不会拼出新旧混合的内容。

分段大小是请求数与首字节之间的取舍：跨区 S3 每次往返 30 至 80ms，GET 按次计费，中小对象按请求数与完成时间优先，一段读完再交出；大对象按首字节优先，首段从 256 KiB 起，响应头之后很快开始写出 body。性能面不覆盖对象存储，首字节与完成时间没有基准测量。

plugin 发布的缺省存储与全部具名 disk 的句柄（及其克隆）读进内存、还没被调用方取走的段合计不超过读缓冲额度。额度取配置键 `object_store.read_buffer_bytes`，缺省 256 MiB，范围 1 MiB 到 4 GiB，越界时 `config check` 预检与启动报同一条配置错误。`ObjectStorePlugin::new()`、`with_stores(stores)` 与 `memory()` 都读这个键；代码里写 `.with_read_buffer_bytes(bytes)` 时覆盖它，范围与校验同配置键。额度只在 plugin 发布句柄之前设定，`ctx.object_store()` 拿到的句柄没有改额度的方法。额度不够时不预取，下一段等到前一段归还额度再读，`timeout` 内等不到返回 `ObjectStoreError::Busy`；单段超过整个额度时按整个额度计。`download` 与 `inline` 准入时按一个完整段取额度，首段读完后只留首段实际长度，差额归还；这只在准入时检查，之后的段仍可能在 `timeout` 内等额度。

`writer(path)` 开始一次分片上传，`write` 按 8 MiB 一片上传，最多 4 片同时在途，`finish` 合并后对象才可见。中途出错时调用 `abort` 清理已上传的分片。

plugin 发布的全部句柄上的分片上传，缓冲与在途字节合计不超过写缓冲额度：配置键 `object_store.write_buffer_bytes`，缺省 256 MiB，范围、覆盖方式（`.with_write_buffer_bytes(bytes)`）与校验同读缓冲额度。一个上传的内存峰值是 4 片在途加 1 片缓冲，共 40 MiB；第一次 `write` 按这个峰值一次取足额度（整个额度小于 40 MiB 时取整个额度），之后不再追加，`finish`、`abort` 或丢弃 writer 时归还。因此内容大小未知时同时进行的上传数是额度 ÷ 40 MiB（缺省 256 MiB 时 6 个）。已知内容不超过 `n` 字节时用 `writer_bounded(path, n)` 创建 writer，准入额度改按 `min(n, 40 MiB)` 取（10 MiB 的上传同时进行 25 个），写入累计超过 `n` 时 `write` 返回错误；`FilePart::store` 在设了 `FileRule::max_bytes` 时自动这样做。多出的上传在第一次 `write` 时等额度，`timeout` 内等不到返回 `ObjectStoreError::Busy`，调用方随后 `abort`；已准入的上传不会再等额度。独自上传的大文件不会因额度停住，额度只限制同时进行的上传。一次 `write` 交来超过 8 MiB 的字节时按片依次放入，内存峰值不变。

`finish` 先等剩余分片传完，再发合并请求。等分片时超过 `timeout` 返回 `TimedOut`（503），对象不会出现；合并请求发出后超过 `timeout` 返回 `ObjectStoreError::CommitUnknown`（504 `object_store_commit_unknown`，`Indeterminate`）：存储端可能已经合并出对象，也可能没有。key 原本没有对象时用 `head` 确认；原本有对象时 `head` 分不清新旧，按没有生效处理，重传同一个 key 是覆盖写。plugin 随后在后台 abort 这次上传：合并没有生效时分片被清掉，对象不出现；abort 得到 404（S3 的 `NoSuchUpload`）说明合并已经生效，只记一条 debug，不当作清理失败。进程在上传途中退出时没有进程接手清理，plugin 启动时也不扫描未完成的上传，S3 bucket 必须配置 `AbortIncompleteMultipartUpload` 生命周期规则回收遗留的分片。

```rust
use kxed_plugin_object_store::{ObjectPath, ObjectStoreError, ObjectStoreClient};

async fn archive(stores: &ObjectStoreClient, from: &ObjectPath, to: &ObjectPath) -> Result<(), ObjectStoreError> {
    let mut reader = stores.reader(from).await?;
    let mut writer = stores.writer(to).await?;
    loop {
        let step = match reader.next_chunk().await {
            Ok(Some(chunk)) => writer.write(chunk).await,
            Ok(None) => break,
            Err(error) => Err(error),
        };
        if let Err(error) = step {
            writer.abort().await?;
            return Err(error);
        }
    }
    writer.finish().await?;
    Ok(())
}
```

其他操作（条件写、按目录一层列举）经 `store()` 取底层 `ObjectStore`，并用 `bounded` 套上同一个超时。

依赖对象存储的 plugin 用 `require_capability::<ObjectStoreCapability>()` 排在本 plugin 之后。`ObjectStorePlugin::with_stores(stores)` 使用调用方构造的存储，不读 `object_store.s3` 与 `object_store.local`，读写缓冲额度照样取 `object_store.read_buffer_bytes` 与 `object_store.write_buffer_bytes`。

### 保存上传的文件

打开本 crate 的 `multipart` feature（facade 同时开 `object-store` 与 `multipart` 时自动带上），`Multipart::next_part` 取到的 `FilePart` 就多一个 `store(&stores, &path)`：边读边写进对象存储，返回 `StoredFile`（`path`、`size`、按内容判定的 `mime`、`e_tag`、`version`）。

<!-- 不编译：README 的 doctest 用默认 feature，没有 Multipart；同一示例在 FilePartStore::store 的 rustdoc 上编译 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use kxed_plugin_object_store::{AppCtxObjectStore, FilePartStore, ObjectPath};

async fn avatar(ctx: AppCtx, mut form: Multipart) -> Result<String, AppErr> {
    let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(1);
    let stores = ctx.object_store()?;
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            let stored = file.store(&stores, &ObjectPath::from("avatars/42")).await?;
            return Ok(format!("{} {}", stored.mime, stored.size));
        }
    }
    Err(AppErr::bad_request("file is required"))
}
```

`path` 是完整的对象 key，由服务端生成（用户 id、记录 id 或随机值），同名对象被覆盖。`file_name()` 是客户端填的，不要拼进 key。对象上不写 `Content-Type`：把 `stored.mime` 与 key 一起落库，下发时按它设置响应头，并遵守 [`SECURITY.md`](../../SECURITY.md) 的下载规则。

| 文件大小 | 写法 | 中途失败后存储里的状态 |
| --- | --- | --- |
| 不足 8 MiB | 读完后一次 PUT，对象原子出现 | 什么都没有 |
| 8 MiB 及以上 | 分片上传，8 MiB 一片，最多 4 片在途，读完后合并 | 已上传的分片被 abort，对象不出现 |

单次上传的内存占用以 5 个分片（40 MiB）为上限，设了 `FileRule::max_bytes` 时再以它为上限；同时进行的上传合计受写缓冲额度约束，见[分段读写](#分段读写)。

写缓冲名额在上传结束前一直被占着，慢速上传可以用很少的数据长时间占住一个名额：客户端先发出超过 8 MiB 的内容，之后在 `server.http.body_idle_timeout`（缺省 30s）内每隔一段时间补一个字节，最长占到 `server.http.body_timeout`（缺省 5m）。占满额度后其他用户的上传收到 503 `object_store_busy`。开放大文件上传的入口要先认证，并给 `SecurityPlugin` 配按用户或来源的限流（`with_rate_limit_key` 或 handler 内的 `RateLimiter`，见 [Security 的来源 key 与限流](../security/README.md#来源-key-与限流)）；`server.http.body_timeout` 与 `server.http.body_idle_timeout` 取业务能接受的最小值，同时把 `FileRule::max_bytes` 设成业务上限，名额随之按文件大小而不是 40 MiB 占用。文件大小由 `FileRule::max_bytes` 与请求体总量 `server.http.max_body_bytes` 限制，对象存储这一侧不再设上限；`max_body_bytes` 默认 2 MiB，接收更大的文件要先调大它。

| 情况 | 结果 |
| --- | --- |
| 超出 `max_bytes` | 413 `file_too_large`，返回前 abort |
| 请求体读到一半出错 | 400 `invalid_body`，返回前 abort |
| 客户端断开，handler 被取消 | 没有响应；分片上传由后台任务 abort |
| 存储超时或 5xx、本机目录所在卷写满 | 503 `object_store_unavailable`，返回前 abort |
| 本机目录没有写权限 | 500 `object_store_failed`，返回前 abort |
| 写缓冲额度在 `timeout` 内等不到 | 503 `object_store_busy`，返回前 abort |
| `finish` 等剩余分片时超时 | 503 `object_store_unavailable`；后台 abort，存储恢复后分片被清掉，对象不出现 |
| 合并请求发出后超时 | 504 `object_store_commit_unknown`，对象可能已经出现；后台 abort，合并没有生效时存储恢复后分片被清掉、对象不出现，已经生效时 abort 得到 404，不记失败 |
| 进程在上传途中退出 | 分片留在存储里，由 bucket 必须配置的 `AbortIncompleteMultipartUpload` 生命周期规则回收 |

abort 超时时清理在后台继续，仍失败只写一条 warn，不改变返回给客户端的错误。一个请求带多个文件时逐个 `store`，前面已写好的对象不会因后面的文件失败而撤销，需要整体成败的业务自己删除已写的 key。

### 图片变体

`variant(path, &spec)` 为已存好的图片生成缩略图，对应 Rails Active Storage 的 `variant`：读出 `path` 的原图，按 EXIF 方向转正，保持比例缩进 `spec` 的宽高之内（原图本来就在框内时保持原尺寸，不放大），按 `spec` 的格式编码后 `put` 到 `<path>.variants/<spec>`，返回这个 key。`spec` 用 `VariantSpec::png(w, h)`、`VariantSpec::jpeg(w, h)`（质量 85，去掉透明通道）或 `VariantSpec::webp(w, h)`（无损）构造，宽高截到 `1..=4096`；它的 `Display` 就是 key 的最后一段，例如 `VariantSpec::webp(200, 200)` 对 `avatars/42` 得到 `avatars/42.variants/200x200.webp`。下发时把 `spec.mime()` 交给 `inline`。

```rust
use axum::http::HeaderMap;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectPath, VariantSpec};

async fn avatar_thumbnail(ctx: AppCtx, headers: HeaderMap) -> Result<axum::response::Response, AppErr> {
    let stores = ctx.object_store()?;
    let spec = VariantSpec::webp(200, 200);
    let key = stores.variant(&ObjectPath::from("avatars/42"), &spec).await?;
    Ok(stores.inline(&key, spec.mime(), &headers).await?)
}
```

变体 key 已存在时直接返回，不读原图，所以同一个规格只生成一次；原图被覆盖后旧变体不会自动失效，换图时用新的原图 key，或先 `delete` 旧变体。两个请求同时生成同一个变体时各自写一次，内容相同，后写的覆盖先写的。写入经 `put`，带镜像的 disk 同样写镜像，只读 disk 上生成新变体返回 `ReadOnly`。`<path>.variants` 与 `path` 是不同的路径段，`list(Some(&path), ..)` 不列出变体，删除原图时要另外删除它的变体。

输入只认 PNG、JPEG、GIF 与 WebP（按内容判定，不看 key 的扩展名），动图只取第一帧。原图是不可信输入，解码前先核对上限，超过任一项不解码：

| 上限 | 值 |
| --- | --- |
| 原图对象大小 | 32 MiB（`head` 与读出后各核对一次） |
| 原图单边 | 16384 像素 |
| 原图像素数 | 4000 万（按头部声明的宽高计算，压缩比极高的小文件也展不开） |
| 解码器自身的缓冲（PNG 元数据块与 ICC 配置文件解压、行缓冲，GIF 不铺满画布的首帧） | 头部探测时为原图大小加 4 MiB，解码时再加像素缓冲；ICC 配置文件解压超出时被丢弃（缩略图不做色彩管理，输出不变），其余超出时不解码 |

原图字节、解码器自身的缓冲、解码后的像素缓冲与缩略图占[读缓冲额度](#分段读写)：先按原图大小与解码器缓冲上限取额度再读出，读完头部后先归还这份额度，再一次取足原图、解码器缓冲上限、两倍像素缓冲（EXIF 方向为旋转 90° 或 270° 时转正要另建一份整图）与三倍缩略图的合计，同样以整个额度为上限，`timeout` 内等不到返回 `Busy`；等待期间不持有探测用的额度，几张大图同时生成变体时依次取到额度，不会各占一段互相等到超时。头部探测与解码编码都在 blocking 线程上进行，各受一次 `timeout`；超时后调用方得到 `TimedOut`，blocking 线程仍把这次解码做完，占的额度随之归还，耗时由像素上限封顶。原图不存在时 `?` 转成 404 `object_store_not_found`；原图不是支持的格式、解码失败或超过上限时返回 `ObjectStoreError::InvalidImage`，响应 422 `object_store_invalid_image`，不写变体。

大图或高并发的场景把 `variant` 放进上传之后提交的 Task 里预先生成，页面只读变体 key。

### 本机目录与内存存储

`ObjectStorePlugin::new()` 按配置选后端：写了 `object_store.local.root` 就把对象存到这个目录，不读 `object_store.s3.*`；否则连接 S3。handler 代码不变，开发环境的配置文件或 `.env` 写一行 `KXED__OBJECT_STORE__LOCAL__ROOT=storage/app`，部署环境改写 `object_store.s3.*`。两段同时配置时预检与启动都以配置错误失败，报错要求只留一种。

```toml
# config/object_store.toml
[local]
root = "storage/app"
```

`root` 的相对路径按进程工作目录解析，start 时不存在就创建；创建失败（例如同名普通文件已存在）时 start 以配置错误失败并回滚，退出码见 [配置预检](../../docs/CONFIGURATION.md#配置预检)；`config check` 预检不碰文件系统，看不出这一项。对象 key 映射到 `root` 下的文件，`..` 与 `.` 段被编码成普通文件名，写不到 `root` 之外。每次写入 fsync 后才返回。本机目录没有签名器，`signed_url` 返回 `ObjectStoreError::Unsigned`，浏览器下载用 `download`。

`ObjectStorePlugin::memory()` 把对象放在进程内存里（`object_store` 的 `InMemory`），不读 `object_store.s3` 与 `object_store.local`，具名 disk 也各用一份进程内存储，集成测试不必起 MinIO 或 RustFS 容器，也不留下文件。对象随进程退出消失，`signed_url` 同样返回 `Unsigned`。

本机目录与内存存储都是进程内数据面 `object_store`：别的进程读不到本进程写的对象。带 `fabric.seeds` 启动的进程里 build 与 `config check` 预检都失败，除非 `fabric.allow_process_local` 列出 `object_store`（例如 `root` 是全部进程挂载的同一个共享目录）；运行期才加入集群时写一次 warn。其他后端（GCS、Azure、自建存储）构造 `Arc<dyn ObjectStore>` 后经 `ObjectStoreClient::new` 交给 `ObjectStorePlugin::with_stores`。

存储超时返回 `ObjectStoreError::TimedOut`，读缓冲额度占满或写缓冲额度等不到返回 `ObjectStoreError::Busy`，`is_unavailable()` 把超时、额度占满、存储 5xx 与连接失败归为暂不可用，本机目录所在卷写满也算；本机目录没有写权限（例如运行中目录被改成只读）重试不会成功，不算暂不可用，归入下面的 500 `object_store_failed`（`Settled`）。`is_not_found()` 判定对象不存在。`ObjectStoreError` 实现 `CallFailure` 与到 `AppErr` 的转换：额度占满 503 `object_store_busy`，其余暂不可用 503 `object_store_unavailable`（两者 `NotExecuted`），对象不存在 404 `object_store_not_found`，写到只读 disk 上 500 `object_store_write_forbidden`，`variant` 的原图不是支持的图片 422 `object_store_invalid_image`（见[图片变体](#图片变体)），主存储已写入而镜像写失败 500 `object_store_mirror_failed`（见[镜像](#镜像)），分片上传合并超时、结局未知 504 `object_store_commit_unknown`（`Indeterminate`，见[分段读写](#分段读写)），其余 500 `object_store_failed`，响应文本固定，存储原文只进日志。ready 时 plugin 对每个存储做一次有界的根目录列举，失败则启动回滚。

## Config

| key | default | contract |
| --- | --- | --- |
| `object_store.s3.bucket` | 无 | 必填，缺失或为空时 `config check` 预检（注册了 `ObjectStorePlugin::new()` 实例时）与 build 都失败；集群内必须一致 |
| `object_store.s3.region` | `us-east-1` | 非空；集群内必须一致 |
| `object_store.s3.endpoint` | 空 | 空串走 AWS 官方端点；兼容存储写完整 URL；集群内必须一致 |
| `object_store.s3.access_key_id`、`object_store.s3.secret_access_key` | 空 | `SecretString`，Debug 与报错脱敏 |
| `object_store.s3.allow_http` | `false` | 允许 `http://` 端点，只用于本地测试存储；`endpoint` 以 `http://` 开头时必须设为 `true`，否则 section 校验报 `endpoint uses http:// but allow_http is false`，预检与 build 同样失败 |
| `object_store.s3.virtual_hosted_style` | `false` | 使用 virtual-hosted 风格寻址 |
| `object_store.s3.timeout` | `10s` | `1s..=300s`；单次存储请求上限，含客户端重试与读完 body；`get`、`put` 的整个对象与分段读写的每一段都要在这个上限内传完 |
| `object_store.local.root` | 空 | 写了这一段就改用本机目录、不读 `object_store.s3`；写了但为空时预检与 build 报 `root is required`；与 `object_store.s3` 同时配置时预检与 build 都失败；本机目录请求的上限固定 10s |
| `object_store.disks.<name>.s3.*`、`object_store.disks.<name>.local.root` | 无 | 具名存储，键与校验同 `object_store.s3.*` 与 `object_store.local.root`，两段只写一段，`memory()` 不读；名字只用 `a-z`、`0-9` 与 `_`，见[具名存储](#具名存储) |
| `object_store.disks.<name>.prefix` | 空 | 这个 disk 的 key 都放在前缀之下，签名 URL 同样带前缀；含空段、`.` 或 `..` 时预检与 start 都失败；各进程必须取同一值（见集群一致键） |
| `object_store.disks.<name>.read_only` | `false` | 为 `true` 时写入返回 `ObjectStoreError::ReadOnly`，签名器只签 `GET` 与 `HEAD`，本机目录不在 start 时创建；各进程必须取同一值（见集群一致键） |
| `object_store.disks.<name>.mirror_to` | 空 | 写了另一个 disk 名时，写入先落本 disk、成功后同步写到那个 disk，读只走本 disk；目标必须存在、可写、不是自己、不再写 `mirror_to`，本 disk 不能是 `read_only`，否则预检与 start 都失败；集群内必须一致，见[镜像](#镜像) |
| `object_store.disks.<name>.mirror_policy` | `fail` | `fail` 或 `warn`，镜像写失败时分别返回 `ObjectStoreError::Mirror` 与只写 warn，两者都计 `kxed_object_store_mirror_failure_total{disk}`；没写 `mirror_to` 时写它失败；各进程必须取同一值（见集群一致键） |
| `object_store.default` | 空 | 写了 disk 名时 `ctx.object_store()` 取这个 disk，不再读 `object_store.s3` 与 `object_store.local`（同时写了时失败）；名字没有配置或与 `with_stores` 同用时预检与 start 都失败；集群内必须一致 |
| `object_store.read_buffer_bytes` | `268435456` | 256 MiB，范围 `1048576`（1 MiB）..=`4294967296`（4 GiB），越界时预检与 start 都报 `read_buffer_bytes must be between`；plugin 发布的全部句柄上读进内存、还没被取走的段合计上限，`new()`、`with_stores(..)` 与 `memory()` 都用它，代码里的 `.with_read_buffer_bytes(bytes)` 覆盖它，见[分段读写](#分段读写) |
| `object_store.write_buffer_bytes` | `268435456` | 256 MiB，范围同上，越界时预检与 start 都报 `write_buffer_bytes must be between`；plugin 发布的句柄上分片上传缓冲与在途的字节合计上限，每个上传第一次写入时按 `min(已知大小上限, 40 MiB)` 准入，大小未知时同时进行的上传数为它 ÷ 40 MiB，三个构造器都用它，代码里的 `.with_write_buffer_bytes(bytes)` 覆盖它，见[分段读写](#分段读写) |

环境变量按 `KXED__OBJECT_STORE__S3__BUCKET` 这样的双下划线分层。

## 多进程

S3 后端下每个进程各自连接同一个存储，对象存在存储里，不在进程内。多进程部署里 `bucket`、`region`、`endpoint`、每个具名 disk 的 `s3.bucket`、`s3.region`、`s3.endpoint`、`prefix`、`read_only`、`mirror_to`、`mirror_policy` 与 `object_store.default` 必须一致，`config check` 报告逐个 disk 给出这些键的指纹，对比方法见[集群一致键](../../docs/CONFIGURATION.md#集群一致键)；disk 没写的键按 null 计指纹，各进程对同一个键要么都写、要么都不写。写了 `local.root` 的 disk 与 `object_store.local.root` 一样是进程内数据面。需要全集群可读的上传、导出文件放在这里；`object_store.local.root` 只有在它是全部进程共享的挂载目录时才能用于多进程，并要在 `fabric.allow_process_local` 里承认。

`FilePart::store` 不在进程里留状态：进行中的上传只存在于接收该请求的进程，读到的内容直接进存储，写好的对象任何进程都能读。同一个 key 被两个进程同时写时后完成的一方生效，要避免覆盖就让 key 带上请求独有的部分。进程在上传途中被杀时没有其他进程接手，客户端重传；留下的分片由 bucket 生命周期规则回收。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-object-store --open` 生成。
