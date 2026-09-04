# Vendored browser assets

版本固定为 Alpine.js 3.14.1，Layout 必须按 Morph -> Alpine core -> Livewire runtime 加载。

- `alpine-morph.min.js`: `https://cdn.jsdelivr.net/npm/@alpinejs/morph@3.14.1/dist/cdn.min.js`, SHA-256 `9be83b7d224bc0ce379c695aa44a630dd136af31beaf7097d6891d5f51127523`
- `alpine.min.js`: `https://cdn.jsdelivr.net/npm/alpinejs@3.14.1/dist/cdn.min.js`, SHA-256 `358d9afbb1ab5befa2f48061a30776e5bcd7707f410a606ba985f98bc3b1c034`

升级时替换两份官方 `cdn.min.js`、更新 `ALPINE_VERSION` 和本文件校验值，不要用 bundler 再打包 Alpine。
