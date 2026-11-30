import { defineConfig } from 'vite-plus'

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    // tests/generated 是 `./app rpc ts` 的原样输出，Rust 侧逐字节比较；lint 与类型检查照常覆盖它。
    ignorePatterns: ['node_modules/**', '**/*.md', 'tests/generated/**'],
  },
  // 运行时会原样写进应用的 kxed-rpc.ts，应用可能开 strict，所以这里按 strict 做类型检查。
  lint: {
    ignorePatterns: ['node_modules/**'],
    options: { typeAware: true, typeCheck: true },
  },
  // 产物只有 `/_rpc/_client.js` 一件；生成的 kxed-rpc.ts 直接内嵌 src/runtime.ts，不经过打包。
  pack: {
    entry: 'src/page.ts',
    format: 'iife',
    platform: 'browser',
    target: 'es2018',
    dts: false,
    sourcemap: false,
    minify: true,
    clean: false,
    hash: false,
    // kxed-runtime::procedure 经 include_str! 内嵌这份产物，所以写进 crates/runtime/assets/procedure/。
    outDir: '../../../../runtime/assets/procedure',
    outputOptions: (options) => ({
      ...options,
      entryFileNames: 'client.js',
    }),
  },
  test: {
    include: ['tests/**/*.test.ts'],
  },
  // 产物在本包之外，任务缓存不能声明它，打包每次都重跑，只有几毫秒。
  run: {
    tasks: {
      bundle: { command: 'vp pack', cache: false },
    },
  },
})
