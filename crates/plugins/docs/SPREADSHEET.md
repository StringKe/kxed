# 导入与导出表格

[官方插件](README.md)

模板、导入和错误回执共用 `TabularSchema`。只处理 CSV 时启用 `spreadsheet`，读写 XLSX 时启用 `spreadsheet-xlsx`。

| 任务 | 从这里开始 |
| --- | --- |
| 生成填写模板 | [定义列、别名与必填项](#统一模式与表头映射) |
| 校验上传文件、导出错行 | [选择导入模式](#导入管线双事务与错误回执) |
| 导出大表 | [按游标读取，超限时调度后台任务](#游标流式导出与异步大表编排) |

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "spreadsheet-xlsx",
] }
```

注册 `SpreadsheetPlugin`，从 `ctx.spreadsheet()?` 读取配置。下面只做同步下载，无需数据库和对象存储。把 `export_products` 接到应用的下载路由，打开 XLSX 应看到一行商品 `SKU-1001`，单价为 99.50。需要写库或异步任务时再启用对应特性。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::spreadsheet::{
    AppCtxSpreadsheet, CellValue, ColumnFormat, ColumnSpec, CursorPage, ExportOptions, SpreadsheetPlugin,
    StreamingExport, TabularFormat, TabularSchema,
};
use kxed::prelude::*;

fn product_schema() -> TabularSchema {
    TabularSchema::new("商品清单")
        .column(
            ColumnSpec::new("sku", "商品编码")
                .aliases(["SKU", "编码"])
                .required()
                .example("SKU-1001"),
        )
        .column(
            ColumnSpec::new("price", "单价")
                .format(ColumnFormat::Currency("¥".into()))
                .required()
                .example("99.50"),
        )
        .column(
            ColumnSpec::new("status", "状态")
                .allowed_values(["active", "draft"])
                .example("active"),
        )
}

async fn export_products(ctx: &AppCtx) -> Result<kxed::http::Response, AppErr> {
    let cfg = ctx.spreadsheet()?;
    let options = ExportOptions::from_config(&cfg, TabularFormat::Xlsx, "products");
    let response = StreamingExport::response(
        options,
        product_schema(),
        None,
        |_cursor, _page_size| async {
            Ok(CursorPage {
                items: vec![("SKU-1001", 99.5_f64, "active")],
                next_cursor: None,
            })
        },
        |(sku, price, status)| {
            vec![
                CellValue::from(*sku),
                CellValue::from(*price),
                CellValue::from(*status),
            ]
        },
        |audit| {
            println!("rows={} ok={}", audit.row_count, audit.succeeded);
        },
    )
    .await?;
    Ok(response)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SpreadsheetPlugin::new())
        .run()
        .await
}
```

## 导入校验与批量导出

### 统一模式与表头映射

1. 用 `ColumnSpec` 定义 `key`、`title`、`aliases`、`required` 和 `sensitive`。用 `ColumnFormat`、`width`、`example` 控制格式、列宽与示例值。
2. 用 `schema.render_template(TabularFormat::Xlsx)` 生成模板。必填列高亮，`description` 生成批注，`allowed_values` 生成下拉选项。用 `TemplateOptions` 调整「填写说明」工作表。只需表头可选 `TabularFormat::Csv`。
3. 调用 `schema.resolve_headers(&raw_headers)`。它去除 UTF-8 BOM、按 NFKC 规范化，忽略大小写及 `*`、`(必填)`、`（必填）`、`(required)` 后缀，按「精确字段名 -> 唯一归一化字段名 -> 唯一标题或别名」依次匹配；单表头对应多个不同字段时在写入前整份拒绝并指明表头，与字段声明顺序无关。带内部保留前缀 `__kxed_receipt_` 的错误回执附列在导入时一律忽略，不映射到业务字段。

示例里「商品编码」「SKU」「编码」对应同一列。空表头、重复列或缺必填列时拒绝导入。额外列见 `HeaderResolution::ignored`。

XLSX 导出会去掉工作表名中的禁用字符和首尾单引号，保留最多 31 个 UTF-16 代码单元。空名称改用 `Sheet`。同一工作簿按小写名称去重，重名时为 `_2`、`_3` 等后缀预留长度，跳过已占用的名称。

### 安全预检与公式注入防护

| 阶段 | 检查 |
| --- | --- |
| 识别文件 | `TabularFormat::detect(filename, bytes)` 将 CSV、TSV、XLSX、XLS、ODS 扩展名与 ZIP、OLE2 或不含 NUL 的 UTF-8 文本比对 |
| 解压前 | `inspect_zip_bytes` 默认限制解压总量 64 MiB、压缩倍率 100 倍 |
| 导出与错误回执 | 保持 `spreadsheet.sanitize_formulas = true`。`sanitize_spreadsheet_cell` 转义文本开头的 `=`、`+`、`-`、`@` 等公式触发符 |

[格式判断](../../spreadsheet/src/format.rs)把 CSV 和 TSV 归为 `TabularFormat::Csv`，把 XLSX、XLS 和 ODS 归为 `TabularFormat::Xlsx`。读 TSV 时还要给 `ImportOptions` 或 `TabularReadOptions` 设 `.with_delimiter(b'\t')`，默认分隔符仍为逗号。导出格式只有 CSV 和 XLSX。

### 导入管线、双事务与错误回执

把文件字节、`TabularSchema`、`ImportOptions`、`RowMapper<T>` 和写入回调 `apply_batch` 传给 `run_import`。**自定义回调负责数据库事务和回滚**。

| `ImportMode` | 校验后怎样调用 `apply_batch` | 适用场景 |
| --- | --- | --- |
| `AllOrNothing` | 有错行则跳过写入，否则将有效行一次传入。校验或回调报告行错误时 `rolled_back = true` | 整份凭证同时生效 |
| `PartialCommit`（默认） | 只传校验通过的行，每批最多 `batch_size` 行，合并各批错误 | 保留正确的商品资料 |

检查 `ImportReport` 的总行数、成功数、失败数、`rolled_back`、忽略列和逐行错误。部分提交时成功行已写入，修正后只重传错行，或按稳定的业务键去重。整批模式下 `rolled_back` 表示导入器对本次处理的判断，自定义回调需要实际实现对应的事务语义。

`report.render_error_receipt(TabularFormat::Xlsx)` 或 CSV 会保留原始值并默认前置保留前缀附列 `__kxed_receipt_line__(行号)` 与 `__kxed_receipt_error__(错误原因)`（`ReceiptColumns::english()` 为 `__kxed_receipt_line__(Row)` 与 `__kxed_receipt_error__(Error)`），重传时自动忽略且不与业务列冲突。原文件已有同名列时不再重复添加。升级前生成的旧版错误回执若包含普通列名「行号」「错误原因」且模式含同名业务列，重传前需先删除前两列。

**错行回执可能包含敏感原值。** `ColumnSpec::sensitive()` 只标记列，[回执生成器](../../spreadsheet/src/import/receipt.rs)不会按这个标记自动遮盖 `raw_values`。分享回执前先处理不应外发的字段并限制下载权限。公式转义不能替代脱敏。

### SeaORM 强类型导入

按数据库启用 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`。下例的 `order::Entity`、`order_schema`、`order_mapper` 和 `order_binder` 由业务定义。`SeaOrmImporter<Entity>` 管理事务。选择部分提交后，批次写入失败会回滚该批并逐行重试。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::spreadsheet::{
    AppCtxSpreadsheet, ImportMode, ImportOptions, SeaOrmImportCtx, SeaOrmImportStrategy,
    SeaOrmImporter,
};
use kxed::prelude::*;

async fn import_orders(
    ctx: &AppCtx,
    filename: Option<&str>,
    bytes: &[u8],
) -> Result<kxed::plugins::spreadsheet::ImportReport, AppErr> {
    let cfg = ctx.spreadsheet()?;
    let options = ImportOptions::from_config(&cfg).with_mode(ImportMode::PartialCommit);
    let report = SeaOrmImporter::<order::Entity>::new((*ctx.db()?).clone(), order_schema())
        .with_options(options)
        .with_strategy(SeaOrmImportStrategy::Upsert)
        .with_ctx(SeaOrmImportCtx::from_app_ctx(ctx))
        .import_bytes(filename, bytes, &order_mapper, &order_binder)
        .await?;
    Ok(report)
}
```

- 只新增选 `InsertOnly`。按租户和业务键新增或更新选 `Upsert`。用 `UpdateOnly` 时，找不到目标行会记错。
- 用 `SeaOrmImportCtx::from_app_ctx(ctx)` 读取可信 `TenantId` 和 `Actor`，写入在 `within_actor` 中执行。`SeaOrmRowBinder` 不应采用文件中的租户 ID。

### 游标流式导出与异步大表编排

先调用 `classify_transfer_size(bytes, estimated_rows, &config)`。默认只要文件超过 2 MiB 或预计超过 1000 行就返回 `Async`。行数传 `None` 时只比较字节数，实际读入后仍可能触发同步上限。该函数只给出建议，任务由应用投递。

**同步导出**用 `StreamingExport::response`。分页回调返回 `CursorPage<T>`，每页用唯一、稳定的排序键生成下一个游标，最后一页返回 `next_cursor: None`；遇到空页但 `next_cursor` 仍有效时会继续翻页，若游标重复或不前进则停止并报失败。CSV 分块输出，XLSX 使用 `constant_memory` 模式。用 `with_leading_sheet` 或 `with_trailing_sheet` 追加静态工作表。`ExportAuditEvent` 仅在响应流完整读完时记一次成功；响应创建前取页失败、读流失败或响应体提前释放中断时仅记一次失败。

**后台导入和导出**需要启用 `object-store`，注册[对象存储](OBJECT-STORE.md)，在应用任务中使用 `AsyncSpreadsheetRunner`。可参考[编排器](../../spreadsheet/src/async_job/mod.rs)和[异步导出测试](../../spreadsheet/tests/seaorm/async_streaming/export.rs)。

| 阶段 | 应用需要做的事 |
| --- | --- |
| 暂存和提交 | 导入先调用 `stage_source_file` 取得对象键。投递 `AsyncImportRequest` 或 `AsyncExportRequest`，保留稳定的 `job_id`、租户和操作者。不要直接相信请求正文传来的身份 |
| 执行导入 | 向 `execute_import` 传入校验和写入回调，按 `SpreadsheetJobProgress` 记录处理、成功和失败行数。实际提交模式取自 `ImportOptions`，与任务中约定的 `mode` 保持一致 |
| 执行导出 | 向 `execute_export` 传入 `ExportOptions` 和分页回调。按已授权的租户过滤每一页，显式设置格式和 `max_rows`。异步导出同样检查行数上限 |
| 检查结果 | 导入有错行才生成 `receipt_key`，导出返回 `output_key`、行数与字节数。签名下载地址是可选值，对象已写入但 URL 为空时先核对签名能力，根据对象键重新授权下载，避免重做业务导入 |
| 通知用户 | 开启 `notify` 并注册 [NotifyPlugin](NOTIFY.md)，用 `SpreadsheetJobNotification::import_finished` 或 `export_ready` 构造通知，再调用 `notify_job_completed`。默认发站内信，额外通道需用 `with_channel` 指定并注册 |

### 与 Fly 管理后台集成

启用 `spreadsheet-xlsx` 和 `livecell-fly`，注册 `SpreadsheetPlugin`。插件用 `fly_transfer_formats(&config)` 注入 CSV 和 XLSX 格式。已配置 `ExportAction` 或 `ImportAction` 的资源可导出 XLSX、上传 XLSX/XLS/ODS、下载模板和失败回执。用 `with_fly_formats(...)` 覆盖格式列表。

## 配置

| 键 | 默认 | 含义 |
| --- | ---: | --- |
| `spreadsheet.max_sync_bytes` | `2097152`（2 MiB） | 同步导入文件大小上限，`1 KiB..=64 MiB` |
| `spreadsheet.max_sync_rows` | `1000` | 同步导入最大数据行数，范围 `1..=max_import_rows` |
| `spreadsheet.max_decompressed_bytes` | `67108864`（64 MiB） | XLSX/ODS 解压总字节上限（防 Zip Bomb），范围 `64 KiB..=1 GiB` |
| `spreadsheet.max_compression_ratio` | `100` | ZIP 容器最大解压倍率，要求 `>= 2` |
| `spreadsheet.max_columns` | `256` | 单张工作表最大列数上限，范围 `1..=1024` |
| `spreadsheet.max_import_rows` | `100000` | 单次完整读取（含异步任务）允许的最大行数 |
| `spreadsheet.max_export_rows` | `10000` | 同步流式导出最大行数，要求 `>= 1` |
| `spreadsheet.batch_size` | `200` | 批量导入每批提交行数，范围 `1..=10000` |
| `spreadsheet.export_page_size` | `500` | 流式导出每次游标分页拉取条数，范围 `1..=10000` |
| `spreadsheet.write_bom` | `true` | CSV 输出是否写入 UTF-8 BOM 以避免桌面软件乱码 |
| `spreadsheet.sanitize_formulas` | `true` | 导出与回执文本单元格是否自动防公式注入 |
| `spreadsheet.download_url_lifetime` | `1h` | 异步导出产物与错误回执签名下载链接有效期，范围 `1s..=7d` |

## 错误语义

用 `spreadsheet_error_of` 或 `?` 将 `SpreadsheetError` 转为 `AppErr`。

| 错误类型 | HTTP 状态码 | 错误码 | 说明 |
| --- | ---: | --- | --- |
| `SyncLimitExceeded` | 413 | `file_too_large` | 文件体积或行数超过同步上限，应改走异步导入任务 |
| `UnsupportedFormat` / `FormatMismatch` | 422 | `invalid_format` | 格式不支持，或文件魔数与扩展名不一致 |
| `ZipBomb` / `TooManyColumns` / `TooManyRows` / `ExportLimitExceeded` | 422 | `invalid_limit` | 触发 Zip Bomb 护栏或超过行列硬上限 |
| `EmptyHeader` / `BlankHeaderColumn` / `DuplicateHeaderColumn` / `MissingRequiredHeaders` / `InvalidUtf8` / `MalformedCsv` / `WorkbookRead` / `RowMapping` / `InvalidInput` | 422 | `spreadsheet_invalid` | 表头缺失重复、编码损坏、工作簿解析或字段映射错误 |
| `Storage` | 503 | `object_store_unavailable` | 对象存储读写暂时不可用 |
| `WorkbookWrite` / `Database` / `Task` / `Notification` / `Io` | 500 | `encode_failed` / `database_failed` / `task_failed` / `notify_failed` / `app_error` | 编码写盘、数据库、任务、通知或底层 I/O 失败 |
