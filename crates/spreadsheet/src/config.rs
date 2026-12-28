use kxed_core::ConfigSection;
use kxed_core::plugin::{Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginResult};
use serde::Deserialize;
use std::time::Duration;

/// 默认同步导入最大文件字节数（2 MiB）。
pub const DEFAULT_MAX_SYNC_BYTES: usize = 2 * 1024 * 1024;
/// 默认同步导入最大数据行数（1,000 行）。
pub const DEFAULT_MAX_SYNC_ROWS: usize = 1_000;
/// 默认 XLSX/ODS 解压总字节数上限（64 MiB）。
pub const DEFAULT_MAX_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
/// 默认 ZIP 最大压缩倍率上限。
pub const DEFAULT_MAX_COMPRESSION_RATIO: u32 = 100;
/// 默认单表最大列数上限（256 列）。
pub const DEFAULT_MAX_COLUMNS: usize = 256;
/// 默认单次完整读取（含异步大文件）允许的最大数据行数。
pub const DEFAULT_MAX_IMPORT_ROWS: usize = 100_000;
/// 默认单次同步导出允许的最大行数。
pub const DEFAULT_MAX_EXPORT_ROWS: u64 = 10_000;
/// 默认导入批量写入块大小。
pub const DEFAULT_BATCH_SIZE: usize = 200;
/// 默认流式导出游标分页大小。
pub const DEFAULT_EXPORT_PAGE_SIZE: usize = 500;
/// 默认异步产物签名下载链接有效期（1 小时）。
pub const DEFAULT_DOWNLOAD_URL_LIFETIME: Duration = Duration::from_secs(3600);

const MIN_SYNC_BYTES: usize = 1024;
const MAX_SYNC_BYTES: usize = 64 * 1024 * 1024;
const MIN_DECOMPRESSED_BYTES: u64 = 64 * 1024;
const MAX_DECOMPRESSED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ALLOWED_COLUMNS: usize = 1_024;
const MIN_DOWNLOAD_LIFETIME: Duration = Duration::from_secs(1);
const MAX_DOWNLOAD_LIFETIME: Duration = Duration::from_secs(7 * 86_400);

/// `[spreadsheet]` 强类型配置段：同步/异步导入导出上限、Zip Bomb 限制与默认编解码行为。
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize, ConfigSection)]
#[config(namespace = "spreadsheet", owners = [SpreadsheetPlugin], check = check_config)]
pub struct SpreadsheetConfig {
    /// 同步导入允许的最大源文件字节数，超限需转入异步大文件任务。
    #[config(default = DEFAULT_MAX_SYNC_BYTES)]
    pub max_sync_bytes: usize,

    /// 同步导入允许的最大数据行数，超限需转入异步大文件任务。
    #[config(default = DEFAULT_MAX_SYNC_ROWS)]
    pub max_sync_rows: usize,

    /// XLSX/ODS 压缩容器解压后的总字节数上限，防御 Zip Bomb。
    #[config(default = DEFAULT_MAX_DECOMPRESSED_BYTES)]
    pub max_decompressed_bytes: u64,

    /// XLSX/ODS 压缩容器允许的最大解压倍率（解压字节 / 压缩字节）。
    #[config(default = DEFAULT_MAX_COMPRESSION_RATIO)]
    pub max_compression_ratio: u32,

    /// 单张工作表允许读取的最大列数。
    #[config(default = DEFAULT_MAX_COLUMNS)]
    pub max_columns: usize,

    /// 单次完整读取（含异步大文件）允许的最大数据行数。
    #[config(default = DEFAULT_MAX_IMPORT_ROWS)]
    pub max_import_rows: usize,

    /// 同步流式导出允许的最大行数，超限需转入异步导出任务。
    #[config(default = DEFAULT_MAX_EXPORT_ROWS)]
    pub max_export_rows: u64,

    /// 批量导入每批提交的行数。
    #[config(default = DEFAULT_BATCH_SIZE)]
    pub batch_size: usize,

    /// 游标分页流式导出每页拉取的记录数。
    #[config(default = DEFAULT_EXPORT_PAGE_SIZE)]
    pub export_page_size: usize,

    /// CSV 输出是否写入 UTF-8 BOM 以兼容桌面 Excel。
    #[config(default = true)]
    pub write_bom: bool,

    /// 文本单元格是否默认启用电子表格公式注入防护。
    #[config(default = true)]
    pub sanitize_formulas: bool,

    /// 异步导出产物与错误回执签名下载链接的有效期。
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_DOWNLOAD_URL_LIFETIME)]
    pub download_url_lifetime: Duration,
}

impl Default for SpreadsheetConfig {
    fn default() -> Self {
        Self {
            max_sync_bytes: DEFAULT_MAX_SYNC_BYTES,
            max_sync_rows: DEFAULT_MAX_SYNC_ROWS,
            max_decompressed_bytes: DEFAULT_MAX_DECOMPRESSED_BYTES,
            max_compression_ratio: DEFAULT_MAX_COMPRESSION_RATIO,
            max_columns: DEFAULT_MAX_COLUMNS,
            max_import_rows: DEFAULT_MAX_IMPORT_ROWS,
            max_export_rows: DEFAULT_MAX_EXPORT_ROWS,
            batch_size: DEFAULT_BATCH_SIZE,
            export_page_size: DEFAULT_EXPORT_PAGE_SIZE,
            write_bom: true,
            sanitize_formulas: true,
            download_url_lifetime: DEFAULT_DOWNLOAD_URL_LIFETIME,
        }
    }
}

fn check_config(config: &SpreadsheetConfig) -> Result<(), String> {
    if !(MIN_SYNC_BYTES..=MAX_SYNC_BYTES).contains(&config.max_sync_bytes) {
        return Err(format!(
            "max_sync_bytes must be between {MIN_SYNC_BYTES} and {MAX_SYNC_BYTES}"
        ));
    }
    if config.max_sync_rows == 0 || config.max_sync_rows > config.max_import_rows {
        return Err("max_sync_rows must be >= 1 and <= max_import_rows".to_owned());
    }
    if !(MIN_DECOMPRESSED_BYTES..=MAX_DECOMPRESSED_BYTES).contains(&config.max_decompressed_bytes) {
        return Err(format!(
            "max_decompressed_bytes must be between {MIN_DECOMPRESSED_BYTES} and {MAX_DECOMPRESSED_BYTES}"
        ));
    }
    if config.max_compression_ratio < 2 {
        return Err("max_compression_ratio must be >= 2".to_owned());
    }
    if config.max_columns == 0 || config.max_columns > MAX_ALLOWED_COLUMNS {
        return Err(format!(
            "max_columns must be between 1 and {MAX_ALLOWED_COLUMNS}"
        ));
    }
    if config.max_export_rows == 0 {
        return Err("max_export_rows must be >= 1".to_owned());
    }
    if config.batch_size == 0 || config.batch_size > 10_000 {
        return Err("batch_size must be between 1 and 10000".to_owned());
    }
    if config.export_page_size == 0 || config.export_page_size > 10_000 {
        return Err("export_page_size must be between 1 and 10000".to_owned());
    }
    if !(MIN_DOWNLOAD_LIFETIME..=MAX_DOWNLOAD_LIFETIME).contains(&config.download_url_lifetime) {
        return Err("download_url_lifetime must be between 1s and 7d".to_owned());
    }
    Ok(())
}

/// [`SpreadsheetPlugin`] 向插件依赖图提供的电子表格能力标记。
pub struct SpreadsheetCapability;

impl PluginCapability for SpreadsheetCapability {}

/// 电子表格插件：在 `build` 阶段注入校验后的 [`SpreadsheetConfig`]。开启 `fly` 时自动注入 Fly `TransferFormats`（含内置 OOXML 导出，叠加 `xlsx` 后升级为完整读写），避免与 `Livecell`/`Fly` 的 `start` 顺序竞态。
#[derive(Clone, Default)]
pub struct SpreadsheetPlugin {
    #[cfg(feature = "fly")]
    fly_formats: Option<kxed_livecell::fly::resource::transfer::TransferFormats>,
}

impl SpreadsheetPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 显式覆盖注入到 Fly 后台的可插拔导入导出格式集合。
    #[cfg(feature = "fly")]
    pub fn with_fly_formats(
        mut self,
        formats: kxed_livecell::fly::resource::transfer::TransferFormats,
    ) -> Self {
        self.fly_formats = Some(formats);
        self
    }
}

impl Plugin for SpreadsheetPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<SpreadsheetCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let config = ctx.config::<SpreadsheetConfig>()?;
        ctx.provide((*config).clone())?;
        #[cfg(feature = "fly")]
        {
            let formats = self
                .fly_formats
                .clone()
                .unwrap_or_else(|| crate::fly_transfer_formats(&config));
            ctx.provide(formats)?;
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "fly"))]
mod fly_plugin_tests {
    use super::SpreadsheetPlugin;
    use kxed_core::plugin::{Plugin, PluginResult, PluginRun};
    use kxed_core::testing::PluginHarness;
    use kxed_livecell::fly::resource::transfer::{ExportColumn, TransferFormats};
    use std::sync::{Arc, Mutex};

    struct EarlyFlyConsumer {
        seen_xlsx: Arc<Mutex<bool>>,
    }

    impl Plugin for EarlyFlyConsumer {
        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            let has_xlsx = ctx
                .app_state()
                .get::<TransferFormats>()
                .is_some_and(|formats| formats.find_export("xlsx").is_some());
            *self.seen_xlsx.lock().unwrap() = has_xlsx;
            Ok(())
        }
    }

    #[tokio::test]
    async fn plugin_injects_fly_transfer_formats_before_other_plugins_start_even_without_xlsx() {
        let seen_xlsx = Arc::new(Mutex::new(false));
        let mut running = PluginHarness::new()
            .plugin(EarlyFlyConsumer {
                seen_xlsx: Arc::clone(&seen_xlsx),
            })
            .plugin(SpreadsheetPlugin::new())
            .boot()
            .await
            .unwrap();

        assert!(
            *seen_xlsx.lock().unwrap(),
            "Fly consumer registered before SpreadsheetPlugin must still observe xlsx TransferFormats"
        );

        let formats = running.require_state::<TransferFormats>().unwrap();
        assert!(formats.find_export("csv").is_some());
        let xlsx = formats.find_export("xlsx").expect("xlsx export format");
        let cols = vec![ExportColumn {
            name: "title".to_owned(),
            label: "Title".to_owned(),
        }];
        let (_, mut session) = xlsx.begin("Items", &cols).unwrap();
        session.write_rows(vec![vec!["Hello".to_owned()]]).unwrap();
        let bytes = session.finish().unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));

        running.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn plugin_with_fly_formats_overrides_default_formats_without_xlsx() {
        let mut running = PluginHarness::new()
            .plugin(SpreadsheetPlugin::new().with_fly_formats(TransferFormats::csv_only()))
            .boot()
            .await
            .unwrap();

        let formats = running.require_state::<TransferFormats>().unwrap();
        assert!(formats.find_export("csv").is_some());
        assert!(formats.find_export("xlsx").is_none());

        running.shutdown().await.unwrap();
    }
}
