import { defineConfig } from 'vite-plus'

// 真实浏览器回归只由 `cargo xtask browser-regression` 调用：它需要运行中的 livecell-foundation，不进入 `vp test` 的单元测试集合。
export default defineConfig({
  test: {
    root: new URL('.', import.meta.url).pathname,
    include: ['**/*.test.ts'],
    globalSetup: './global-setup.ts',
    testTimeout: 120_000,
    hookTimeout: 60_000,
    // 页面用例各用独立 context，文件内并发；文件之间串行，interactions 的 morph 预算不与页面用例争 CPU。
    fileParallelism: false,
    maxConcurrency: 6,
  },
})
