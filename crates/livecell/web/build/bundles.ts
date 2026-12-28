// 打包入口与它在 ../assets 里的产物文件名；打包配置和 copy-static.mjs 共用。
export const BUNDLES = [
  ['src/index.ts', 'runtime.js'],
  ['src/bundles/sdui-components.ts', 'kxed-sdui-components.js'],
  ['src/bundles/form-widgets.ts', 'kxed-form-widgets.js'],
  ['src/bundles/richtext.ts', 'kxed-richtext.js'],
  ['src/bundles/table-grid.ts', 'kxed-table-grid.js'],
  ['src/bundles/passkey.ts', 'kxed-passkey.js'],
  ['src/bundles/upload.ts', 'kxed-upload.js'],
  ['src/bundles/ui-extras.ts', 'kxed-ui-extras.js'],
  ['src/bundles/clients.ts', 'kxed-clients.js'],
] as const
