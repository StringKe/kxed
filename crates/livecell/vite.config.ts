import { defineConfig } from 'vite-plus'
import { internProperties } from './browser-build/intern.mjs'

const BUNDLES = [
  ['browser/index.ts', 'runtime.js'],
  ['browser/bundles/sdui-components.ts', 'kxed-sdui-components.js'],
  ['browser/bundles/form-widgets.ts', 'kxed-form-widgets.js'],
  ['browser/bundles/table-grid.ts', 'kxed-table-grid.js'],
  ['browser/bundles/passkey.ts', 'kxed-passkey.js'],
  ['browser/bundles/upload.ts', 'kxed-upload.js'],
  ['browser/bundles/ui-extras.ts', 'kxed-ui-extras.js'],
  ['browser/bundles/clients.ts', 'kxed-clients.js'],
] as const

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    // Markdown 由 docs-check 管：它要求「不编译」注释紧贴代码围栏，格式化器会在两者之间插空行。
    ignorePatterns: ['assets/**', 'node_modules/**', '**/*.md'],
  },
  lint: {
    // assets 里只有 echarts-driver.js、heatmap-overlay.js、theme.js 是手写源码，其余为打包产物与 vendor。
    ignorePatterns: ['assets/runtime.js', 'assets/kxed-*.js', 'assets/vendor/**', 'assets/*.css', 'assets/*.map', 'node_modules/**'],
    // typeCheck 按 tsconfig.json（strict）检查 browser/**/*.ts，需与 typeAware 同时开启。
    options: { typeAware: true, typeCheck: true },
    // Alpine 调方法时把 this 绑到求值元素的合并作用域，嵌套组件的同名状态会遮住本组件；组件在 init 里记下自己根元素上的 this，后续方法都经它读写。
    overrides: [{ files: ['browser/components/**'], rules: { 'typescript/no-this-alias': 'off' } }],
  },
  // 核心 runtime.js 与按需功能包共用同一套 IIFE 打包规则：不发布独立 SDK、不产出 dts，也不开启 clean 以免删掉同目录 vendor 与 CSS。
  pack: BUNDLES.map(([entry, fileName]) => ({
    entry,
    format: 'iife' as const,
    platform: 'browser' as const,
    target: 'es2022' as const,
    dts: false,
    sourcemap: true,
    // minify 是硬要求：code-shape 对 assets/*.js 同样限 350 行。
    minify: true,
    plugins: [internProperties()],
    clean: false,
    hash: false,
    outDir: 'assets',
    outputOptions: (options) => ({
      ...options,
      comments: false,
      entryFileNames: fileName,
    }),
  })),
  test: {
    include: ['browser/**/*.test.mjs'],
    hookTimeout: 60_000,
    maxWorkers: 6,
  },
  run: {
    tasks: {
      bundle: {
        command: 'vp pack',
        cache: {
          input: ['browser/**/*.ts', 'browser-build/**/*.mjs', 'package.json', 'package-lock.json', 'tsconfig.json', 'vite.config.ts'],
          output: BUNDLES.flatMap(([, fileName]) => [`assets/${fileName}`, `assets/${fileName}.map`]),
        },
      },
    },
  },
})
