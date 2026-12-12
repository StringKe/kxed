import { defineConfig } from 'vite-plus'

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    // Markdown 由 docs-check 管：它要求「不编译」注释紧贴代码围栏，格式化器会在两者之间插空行。
    ignorePatterns: ['assets/**', 'node_modules/**', '**/*.md'],
  },
  lint: {
    ignorePatterns: ['assets/**', 'node_modules/**'],
    // Alpine 调方法时把 this 绑到求值元素的合并作用域，嵌套组件的同名状态会遮住本组件；组件在 init 里记下自己根元素上的 this，后续方法都经它读写。
    overrides: [{ files: ['browser/components/**'], rules: { 'typescript/no-this-alias': 'off' } }],
  },
  // 只有一条产物链。runtime 的接入点是页面里的 window.$kxed，第三方用普通脚本注册插件，不安装 npm 包也不消费类型声明，因此既不需要 globalName 也不需要 dts。
  pack: {
    entry: 'browser/index.ts',
    format: 'iife',
    platform: 'browser',
    target: 'es2022',
    dts: false,
    sourcemap: true,
    // minify 是硬要求：code-shape 对 assets/runtime.js 同样限 350 行，未压缩产物是三千行。
    minify: true,
    // outDir 与仓库内 vendor IIFE、主题 CSS 共用 assets/，clean 会把它们一并删掉。
    clean: false,
    hash: false,
    outDir: 'assets',
    outputOptions: (options) => ({
      ...options,
      comments: false,
      entryFileNames: 'runtime.js',
    }),
  },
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
          input: ['browser/**/*.ts', 'package.json', 'package-lock.json', 'tsconfig.json', 'vite.config.ts'],
          output: ['assets/runtime.js', 'assets/runtime.js.map'],
        },
      },
    },
  },
})
