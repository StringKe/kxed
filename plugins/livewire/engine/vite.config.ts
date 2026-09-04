import { defineConfig } from 'vite-plus'

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    ignorePatterns: ['assets/**', 'node_modules/**'],
  },
  lint: {
    ignorePatterns: ['assets/**', 'node_modules/**'],
  },
  pack: [
    {
      entry: ['browser/index.ts'],
      format: ['iife'],
      globalName: 'KxedLivewire',
      platform: 'browser',
      target: 'es2017',
      dts: false,
      sourcemap: true,
      minify: true,
      clean: false,
      hash: false,
      outDir: 'assets',
      outputOptions: (options) => ({
        ...options,
        entryFileNames: 'runtime.js',
      }),
    },
    {
      entry: ['browser/api.ts'],
      format: ['esm'],
      platform: 'browser',
      target: 'es2017',
      dts: { emitDtsOnly: true },
      clean: false,
      hash: false,
      outDir: 'assets',
      outputOptions: (options) => ({
        ...options,
        entryFileNames: (chunk) => (chunk.name.endsWith('.d') ? 'api.d.ts' : 'api.js'),
      }),
    },
  ],
  test: {
    include: ['browser/**/*.test.mjs'],
  },
  run: {
    tasks: {
      bundle: {
        command: 'vp pack',
        input: ['browser/**/*.ts', 'package.json', 'package-lock.json', 'tsconfig.json', 'vite.config.ts'],
        output: ['assets/runtime.js', 'assets/runtime.js.map', 'assets/api.d.ts'],
      },
    },
  },
})
