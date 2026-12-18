# kxed-spreadsheet

在应用中启用 `spreadsheet` 读写 CSV。需要 Excel 工作簿时加上 `spreadsheet-xlsx`。入口为 `kxed::plugins::spreadsheet`，独立项目可直接依赖 `kxed-spreadsheet`。

## 选择依赖

直接依赖本包时按左列选特性。经主包调用时先启用 `spreadsheet`，再组合右列的特性。

| 本包特性 | 入口 | 主包附加特性 |
| --- | --- | --- |
| 默认 | `CsvReader`、`CsvWriter`、`TabularSchema`、`run_import`、`StreamingExport` | 无 |
| `xlsx` | `inspect_zip_bytes`、`XlsxReader`、`XlsxWriter` | `spreadsheet-xlsx` |
| `seaorm` | `SeaOrmImporter`、`SeaOrmRowBinder` | 选择 `seaorm-sqlite`、`seaorm-postgres` 或 `seaorm-mysql` |
| `object-store` | `AsyncSpreadsheetRunner`，保存源文件、导出文件和错误回执 | `object-store` |
| `notify` | `notify_job_completed`，发送完成通知 | `notify` |
| `fly` | `fly_transfer_formats`、`MultiSheetExport`。读取 Excel 再启用 `xlsx` | `livecell-fly` |

## 导入一份文件

1. 用 `TabularSchema` 和 `ColumnSpec` 声明允许的列，用 `RowMapper` 将行映射为业务输入。解析工作簿前检查压缩容器的大小、解压总量和倍率。
2. 调用 `classify_transfer_size(bytes, estimated_rows, &config)` 判断处理方式。默认文件超过 2 MiB 或估计行数超过 1000 行时返回 `Async`。没有行数估计时只比较字节数。这个判断不会自动提交后台任务。
3. 用 `ImportOptions::with_mode` 选择提交方式。默认 `PartialCommit` 分批处理校验通过的行，并把失败行写入回执。`AllOrNothing` 发现校验错误后不会调用写入函数，全部合法时一次提交给回调。自行实现回调时由回调负责数据库事务和回滚。
4. 即使 `run_import` 返回 `Ok`，也要检查 `ImportReport` 中的 `succeeded_rows`、`failed_rows`、`rolled_back` 和 `errors`。部分成功时只修复失败行，避免重新导入已提交的数据。

## 导出与核对

XLSX 以二进制浮点数存储数字。`CellValue::Integer` 中可以精确表示的值写成数字，其余写成完整的十进制文本。例如 9007199254740992 仍是数字，9007199254740993 会写成文本。JSON 无符号整数和自定义导入回执的行号超过 `i64::MAX` 时也保留为文本。需要保留前导零的编号请直接使用 `CellValue::Text`。

导入整数列时，`MappedRow::parse_i64` 接受范围内的整数值和十进制整数字符串。浮点数含有小数部分或超出 `i64` 范围时返回字段错误。工作簿写入前已经舍入的数字无法还原。详见[整数往返测试](tests/xlsx/integers.rs)。

大结果集通过 `StreamingExport` 和 `CursorPage` 分页读取，使用稳定排序列和唯一键确定下一页位置。列名、单元格类型、下载文件名和行数上限由表结构与 `ExportOptions` 决定。异步导出先确认任务成功，再发出下载通知。

[CSV 导入与回执](tests/csv/main.rs) · [XLSX 流式响应](tests/xlsx/streaming_response.rs) · [SeaORM 大表处理](tests/seaorm/async_streaming/mod.rs) · [配置、错误和 Fly 集成](../plugins/docs/SPREADSHEET.md)

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
