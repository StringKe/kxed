import { defineConfig } from 'vite-plus'
import { E2E_TEST_TIMEOUT_MS, EVENT_LIMIT_MS } from '../test/limits.ts'

// 真实进程回归只由 `cargo xtask gate --only vite-integration` 调用，不进入 `vp test` 单元测试集。
export default defineConfig({
  test: {
    root: import.meta.dirname,
    include: ['**/*.test.ts'],
    testTimeout: E2E_TEST_TIMEOUT_MS,
    hookTimeout: EVENT_LIMIT_MS,
    fileParallelism: false,
  },
})
