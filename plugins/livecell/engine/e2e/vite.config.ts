import { defineConfig } from 'vite-plus'

// 真实浏览器回归只由 `cargo xtask browser-regression` 调用：它需要运行中的 livecell-foundation，不进入 `vp test` 的单元测试集合。
export default defineConfig({
  test: {
    root: __dirname,
    include: ['**/*.test.mjs'],
    testTimeout: 120_000,
    hookTimeout: 60_000,
    fileParallelism: false,
  },
})
