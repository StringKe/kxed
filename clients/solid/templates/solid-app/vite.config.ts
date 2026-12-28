import { defineConfig } from 'vite'
import solidPlugin from '@solidjs/vite-plugin'
// kxed-vite.ts 由应用自己的 kxed 版本导出，不从 npm 安装：在 Rust 工程根目录运行 `cargo run -- vite plugin <本目录>/kxed-vite.ts`。
import { kxed } from './kxed-vite.ts'

export default defineConfig(({ isSsrBuild }) => ({
  base: '/',
  plugins: [
    solidPlugin({ ssr: true }),
    kxed({
      backend: { mode: 'spawn' },
      types: {
        out: 'src/kxed-rpc.ts',
        target: (process.env.KXED_TARGET as 'web' | 'tauri' | 'capacitor' | 'webview' | undefined) ?? 'web',
      },
      ssr: {
        entry: 'src/entry-server.tsx',
        outDir: 'dist/server',
      },
      delivery: {
        outDir: 'dist/delivery',
      },
      pwa: {
        enabled: true,
      },
    }),
  ],
  resolve: {
    conditions: isSsrBuild
      ? ['solid', 'worker', 'browser', 'module', 'import', 'default']
      : ['solid', 'browser', 'module', 'import', 'default'],
  },
  // Web SSR 沙箱只能解析少数内置模块，npm 依赖必须打进服务端产物。
  ssr: {
    noExternal: true,
    target: 'webworker',
  },
  build: isSsrBuild
    ? {
        ssr: 'src/entry-server.tsx',
        outDir: 'dist/server',
        rollupOptions: {
          output: {
            entryFileNames: 'ssr.js',
            format: 'es',
          },
        },
      }
    : {
        outDir: 'dist/web',
      },
}))
