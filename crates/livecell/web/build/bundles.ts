// 打包入口与它在 ../assets 里的产物文件名；打包配置和 copy-static.mjs 共用。
export const BUNDLES = [
  ['src/entries/theme.ts', 'theme.js'],
  ['src/entries/runtime.ts', 'runtime.js'],
  ['src/entries/sdui-components.ts', 'kxed-sdui-components.js'],
  ['src/entries/form-widgets.ts', 'kxed-form-widgets.js'],
  ['src/entries/richtext.ts', 'kxed-richtext.js'],
  ['src/entries/table-grid.ts', 'kxed-table-grid.js'],
  ['src/entries/passkey.ts', 'kxed-passkey.js'],
  ['src/entries/upload.ts', 'kxed-upload.js'],
  ['src/entries/ui-extras.ts', 'kxed-ui-extras.js'],
  ['src/entries/clients.ts', 'kxed-clients.js'],
] as const
