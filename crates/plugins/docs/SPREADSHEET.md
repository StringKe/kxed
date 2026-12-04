# 电子表格导入导出（Spreadsheet）

> 归属 [kxed](https://crates.io/crates/kxed) 插件生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包主页](https://crates.io/crates/kxed)

提供覆盖 CSV 与 XLSX 的全链路表格读写、模式声明与导入导出编排。一次声明 `TabularSchema` 即可同时驱动标准模板下载、表头别名映射、公式注入防护、Zip Bomb 安全预检、双事务模式落库与可修改重传的错误行回执；同时支持游标分页流式导出、SeaORM 强类型导入、异步大表编排与 Fly 管理后台即插即用 XLSX 适配。

```mermaid
flowchart LR
    schema["TabularSchema（列定义 + 别名 + 格式）"] --> tpl["render_template（标准空白模板 + 填写说明）"]
    schema --> imp["TabularReader + run_import / SeaOrmImporter"]
    imp --> guard["魔数校验 + Zip Bomb 预检 + 行列上限"]
    guard --> receipt["ImportReport + render_error_receipt（失败回执）"]
    schema --> exp["StreamingExport（游标分页流式 CSV / XLSX）"]
    exp --> big["大表转 AsyncSpreadsheetRunner + ObjectStore + Notify"]
```

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `spreadsheet`（仅 CSV，零额外重依赖）或 `spreadsheet-xlsx`（含 XLSX/XLS/ODS 读写）；按需搭配 `seaorm-*`、`object-store`、`notify` 或 `livecell-fly`：

```toml
[dependencies]
kxed = { version = "0.0.16-alpha", features = [
    "spreadsheet-xlsx",
    "seaorm-sqlite",
    "object-store",
] }
```

注册 `SpreadsheetPlugin::new()` 后，即可通过 `ctx.spreadsheet()?` 读取校验后的 `[spreadsheet]` 配置，并结合 `TabularSchema` 完成模板生成、导入与流式导出：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::spreadsheet::{
    CellValue, ColumnFormat, ColumnSpec, CursorPage, ExportOptions, SpreadsheetPlugin,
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

async fn export_products(ctx: &AppCtx) -> Result<kxed::axum::response::Response, AppErr> {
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
            tracing::info!(rows = audit.row_count, ok = audit.succeeded, "export done");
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

## 核心用法

### 统一模式与表头映射

`TabularSchema` 集中维护每列的 `ColumnSpec`（规范键 `key`、展示名 `title`、别名字典 `aliases`、Excel 数字格式 `ColumnFormat`、列宽 `width`、`required`、`sensitive`、`example`、`description` 与 `allowed_values`）：

- **宽容表头解析**：`schema.resolve_headers(&raw_headers)` 自动去除 UTF-8 BOM、执行 NFKC 规范化、忽略大小写与常见必填后缀（`*`、`(必填)`、`（必填）`、`(required)`），按 `key`、`title` 与 `aliases` 映射列下标；发现空列名、重复列名或缺失必填列时直接拒绝，未知附加列记录在 `HeaderResolution::ignored` 中。
- **一键模板生成**：调用 `schema.render_template(TabularFormat::Csv | TabularFormat::Xlsx)` 生成标准空白模板。XLSX 模板自动突出显示必填表头、为带 `description` 的列添加单元格批注、为带 `allowed_values` 的列设置下拉数据校验，并附加「填写说明」工作表（可通过 `TemplateOptions` 调整）。

### 安全预检与公式注入防护

处理用户上传或导出的表格数据时，插件默认开启多层安全防线：

- **扩展名与魔数双校验**：`TabularFormat::detect(filename, bytes)` 同时比对文件扩展名（`.csv`/`.tsv`/`.xlsx`/`.xls`/`.ods`）与字节魔数（ZIP/OLE2 或无 NUL 的 UTF-8 文本），拦截伪造扩展名上传。
- **Zip Bomb 预检**：读取任何 ZIP 容器工作簿前，先由 `inspect_zip_bytes` 校验解压总字节数（默认上限 64 MiB）与压缩倍率（默认上限 100 倍），阻断解压内存爆炸。
- **电子表格公式防注入**：开启 `spreadsheet.sanitize_formulas`（默认 `true`）时，所有导出与错误回执的文本单元格均经 `kxed_utils::text::sanitize_spreadsheet_cell` 转义前导公式触发符（`=`、`+`、`-`、`@` 等），防止在桌面表格软件中触发 DDE 或公式执行。

### 导入管线、双事务与错误回执

通用导入入口 `run_import` 接收原始字节、`TabularSchema`、`ImportOptions`、`RowMapper<T>` 与分批写入回调 `apply_batch`：

| `ImportMode` | 事务语义 | 适用场景 |
| --- | --- | --- |
| `ImportMode::AllOrNothing` | 校验阶段或落库阶段任一行失败即整份回滚，`ImportReport::rolled_back = true` | 财务凭证、库存期初等必须整体生效的导入 |
| `ImportMode::PartialCommit`（默认） | 按 `batch_size` 分批提交，批内异常时自动降级逐行落库并收集失败明细，其余合法行保留 | 运营批量录单、商品资料更新等容错导入 |

导入完成后返回的 `ImportReport` 包含总行数、成功数、失败数、忽略列与逐行错误 `Vec<ImportRowError>`。调用 `report.render_error_receipt(TabularFormat::Csv | TabularFormat::Xlsx)` 可直接生成附加「行号」「错误原因」两列并保留原始单元格值的回执文件，运营修正后可直接重新上传（英文表头可用 `ReceiptColumns::english()`）。

### SeaORM 强类型导入

开启任一 `seaorm-*` 特性后，使用 `SeaOrmImporter<Entity>` 将解析出的业务模型安全写入数据库：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::spreadsheet::{
    ImportMode, ImportOptions, SeaOrmImportCtx, SeaOrmImportStrategy, SeaOrmImporter,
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

- **三种写入策略**：`InsertOnly`（仅插入）、`Upsert`（按租户与业务键查重后更新或插入）、`UpdateOnly`（目标不存在记为失败行）。
- **租户与审计透传**：`SeaOrmImportCtx::from_app_ctx(ctx)` 从已认证身份提取可信 `TenantId` 与 `Actor`，自动包裹在 `within_actor` 审计上下文中执行；`SeaOrmRowBinder` 严禁信任表格列里传入的伪造租户 ID。

### 游标流式导出与异步大表编排

- **同步流式导出**：`StreamingExport::response` 通过游标分页（`CursorPage<T>`）拉取数据，CSV 逐块吐出响应体，XLSX 采用 `constant_memory` 写模式控制内存，并支持通过 `ExportOptions::with_leading_sheet` / `with_trailing_sheet` 附加「汇总概览」「口径说明」等静态工作表；流完成或中断时回调 `ExportAuditEvent` 便于记录下载审计。
- **同步与异步分流**：调用 `classify_transfer_size(bytes, estimated_rows, &config)` 自动判断走 `TransferDispatchMode::Sync` 还是 `TransferDispatchMode::Async`（默认 `<= 2 MiB` 且 `<= 1,000` 行同步直出）。
- **异步大表执行与通知**：同时开启 `object-store` 后，在后台 `#[task]` 中用 `AsyncSpreadsheetRunner` 暂存上传文件（`stage_source_file`）、执行异步导入（`execute_import` 自动上传失败回执并签发限时下载链接）或异步导出（`execute_export` 产物落对象存储并签发限时链接）；开启 `notify` 后可直接调用 `notify_job_completed` 推送 `SpreadsheetJobNotification` 站内信或邮件通知。

### 与 Fly 管理后台集成

当应用同时开启 `spreadsheet-xlsx` 与 `livecell-fly` 并注册 `SpreadsheetPlugin::new()` 时，插件启动阶段自动向 `AppState` 注入包含 CSV 与 XLSX 的 `TransferFormats`（基于 `fly_transfer_formats(&config)`）。Fly 后台中挂载了 `ExportAction` / `ImportAction` 的 Resource 自动获得 Excel（`.xlsx`）列表导出、`.xlsx/.xls/.ods` 上传解析、Excel 模板下载与失败行回执下载，无需修改业务 Resource 代码；如需定制格式列表可调用 `SpreadsheetPlugin::new().with_fly_formats(...)`。

## 配置

| 键 | 缺省 | 范围与含义 |
| --- | ---: | --- |
| `spreadsheet.max_sync_bytes` | `2097152`（2 MiB） | 同步导入源文件字节上限，范围 `1 KiB..=64 MiB`，超限转异步任务 |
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

`SpreadsheetError` 经 `spreadsheet_error_of`（或 `?` 自动转换）映射为 `AppErr`：

| 错误类型 | HTTP 状态码 | 错误码 | 说明 |
| --- | ---: | --- | --- |
| `SyncLimitExceeded` | 413 | `file_too_large` | 文件体积或行数超过同步上限，应改走异步导入任务 |
| `UnsupportedFormat` / `FormatMismatch` | 422 | `invalid_format` | 格式不支持，或文件魔数与扩展名不一致 |
| `ZipBomb` / `TooManyColumns` / `TooManyRows` / `ExportLimitExceeded` | 422 | `invalid_limit` | 触发 Zip Bomb 护栏或超过行列硬上限 |
| `EmptyHeader` / `BlankHeaderColumn` / `DuplicateHeaderColumn` / `MissingRequiredHeaders` / `InvalidUtf8` / `MalformedCsv` / `WorkbookRead` / `RowMapping` / `InvalidInput` | 422 | `spreadsheet_invalid` | 表头缺失重复、编码损坏、工作簿解析或字段映射错误 |
| `Storage` | 503 | `object_store_unavailable` | 对象存储读写暂时不可用 |
| `WorkbookWrite` / `Database` / `Task` / `Notification` / `Io` | 500 | `encode_failed` / `database_failed` / `task_failed` / `notify_failed` / `app_error` | 编码写盘、数据库、任务、通知或底层 I/O 失败 |
