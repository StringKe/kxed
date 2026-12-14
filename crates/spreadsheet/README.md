# kxed-spreadsheet

在应用中启用 `spreadsheet` 读写 CSV。需要 Excel 工作簿时加上 `spreadsheet-xlsx`。入口为 `kxed::plugins::spreadsheet`，独立项目可直接依赖 `kxed-spreadsheet`。

- 导入时先检查文件格式和列名。校验失败时，按错误回执定位行和列。
- 导出大量数据时用游标分批读取，避免整表留在内存。
- 后台任务和 Fly 集成见[表格导入导出](../plugins/docs/SPREADSHEET.md)。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
