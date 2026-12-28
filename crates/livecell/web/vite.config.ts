import { defineConfig } from 'vite-plus'
import { BUNDLES } from './build/bundles.ts'

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    // 样式与手写脚本逐字节复制到 ../assets，格式化会改变下发内容和资源地址里的哈希。
    // Markdown 由 docs-check 管：它要求「不编译」注释紧贴代码围栏，格式化器会在两者之间插空行。
    ignorePatterns: ['src/styles/**', 'src/scripts/**', 'node_modules/**', '**/*.md'],
  },
  lint: {
    ignorePatterns: ['src/styles/**', 'node_modules/**'],
    // typeCheck 按 tsconfig.json（strict）检查 src 与 build 下的 .ts，需与 typeAware 同时开启。
    options: { typeAware: true, typeCheck: true },
    // Alpine 调方法时把 this 绑到求值元素的合并作用域，嵌套组件的同名状态会遮住本组件；组件在 init 里记下自己根元素上的 this，后续方法都经它读写。
    overrides: [{ files: ['src/components/**', 'src/patterns/**', 'src/shell/**'], rules: { 'typescript/no-this-alias': 'off' } }],
  },
  // 核心 runtime.js 与按需功能包共用同一套 IIFE 打包规则：不发布独立 SDK、不产出 dts，也不开启 clean 以免删掉同目录 vendor 与 CSS。
  pack: BUNDLES.map(([entry, fileName]) => ({
    entry,
    format: 'iife' as const,
    platform: 'browser' as const,
    target: 'es2022' as const,
    dts: false,
    sourcemap: true,
    minify: true,
    clean: false,
    hash: false,
    // 别名拼错时打包器只警告，并把它当成外部依赖打出坏包。
    failOnWarn: true,
    outDir: '../assets',
    outputOptions: (options) => ({
      ...options,
      comments: false,
      entryFileNames: fileName,
    }),
  })),
  test: {
    include: ['src/**/__tests__/**/*.test.mjs', 'tests/integration/**/*.test.mjs'],
    hookTimeout: 60_000,
    maxWorkers: 6,
  },
  run: {
    tasks: {
      // 产物在本包之外，任务缓存不能声明它，每次都重新打包和复制。
      bundle: { command: 'vp pack && node build/copy-static.mjs', cache: false },
    },
  },
})
