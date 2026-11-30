import fs from 'node:fs'
import path from 'node:path'
import { defineConfig } from 'vite-plus'

function emitSingleFileTs(): void {
  const dir = path.resolve(import.meta.dirname)
  const bundlePath = path.join(dir, 'dist', 'kxed-vite.mjs')
  const optionsPath = path.join(dir, 'src', 'options.ts')
  const outPath = path.join(dir, 'dist', 'kxed-vite.ts')

  const optionsSrc = fs.readFileSync(optionsPath, 'utf8')
  const marker = '// --- runtime ---'
  const splitAt = optionsSrc.indexOf(marker)
  if (splitAt === -1) {
    throw new Error('src/options.ts 缺少类型与运行时分隔标记')
  }
  const typeSection = optionsSrc
    .slice(0, splitAt)
    .replace(/^import\s+path\s+from\s+['"]node:path['"]\r?\n/, '')
    .replace(/import\s+type\s+\{\s*ProxyOptions\s*\}\s+from\s+['"]vite['"]/, "import type { Plugin, ProxyOptions } from 'vite'")
    .trim()

  const bundleSrc = fs.readFileSync(bundlePath, 'utf8').trim()
  const exportPattern = /export\{([^}]+)\};?$/
  const match = exportPattern.exec(bundleSrc)
  if (!match) {
    throw new Error('vp pack 产物缺少预期的 export 语句')
  }
  const bindings = new Map<string, string>()
  for (const part of match[1].split(',')) {
    const [local, exported] = part.trim().split(/\s+as\s+/)
    bindings.set((exported ?? local).trim(), local.trim())
  }
  const revId = bindings.get('KXED_PLUGIN_REV')
  const kxedId = bindings.get('kxed')
  if (!revId || !kxedId) {
    throw new Error('vp pack 产物缺少 KXED_PLUGIN_REV 或 kxed 导出')
  }

  const body = bundleSrc.slice(0, match.index).trimEnd()
  const finalTs = ['// @ts-nocheck', typeSection, body, `export const KXED_PLUGIN_REV: string = ${revId}`, `export const kxed: (options?: KxedPluginOptions) => Plugin = ${kxedId}`, ''].join('\n')

  fs.writeFileSync(outPath, finalTs, 'utf8')
  fs.unlinkSync(bundlePath)
}

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    ignorePatterns: ['node_modules/**', 'dist/**', '**/*.md'],
  },
  lint: {
    ignorePatterns: ['node_modules/**', 'dist/**'],
    options: { typeAware: true, typeCheck: true },
  },
  pack: {
    entry: 'src/index.ts',
    format: 'esm',
    platform: 'node',
    target: 'node20',
    dts: false,
    sourcemap: false,
    minify: true,
    clean: true,
    hash: false,
    outDir: 'dist',
    deps: { neverBundle: ['vite'] },
    outputOptions: (options) => ({
      ...options,
      entryFileNames: 'kxed-vite.mjs',
    }),
    onSuccess: emitSingleFileTs,
  },
  test: {
    include: ['test/**/*.test.ts'],
  },
  run: {
    tasks: {
      bundle: {
        command: 'vp pack',
        cache: {
          input: ['src/**/*.ts', 'package.json', 'package-lock.json', 'tsconfig.json', 'vite.config.ts'],
          output: ['dist/kxed-vite.ts'],
        },
      },
    },
  },
})
