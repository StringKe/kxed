import { defineConfig } from 'vite'
import solidPlugin from '@solidjs/vite-plugin'

export default defineConfig(({ isSsrBuild }) => ({
  base: '/',
  plugins: [solidPlugin({ ssr: true })],
  resolve: {
    conditions: isSsrBuild
      ? ['solid', 'worker', 'browser', 'module', 'import', 'default']
      : ['solid', 'browser', 'module', 'import', 'default'],
  },
  ssr: {
    noExternal: true,
    target: 'webworker',
  },
  build: isSsrBuild
    ? {
        copyPublicDir: false,
        ssr: 'src/entry-server.tsx',
        outDir: 'dist/server',
        emptyOutDir: true,
        rollupOptions: {
          output: {
            entryFileNames: 'ssr.js',
            format: 'es',
          },
        },
      }
    : {
        outDir: 'dist/web',
        emptyOutDir: true,
      },
}))
