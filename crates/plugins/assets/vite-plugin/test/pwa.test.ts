import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import type { ResolvedConfig } from 'vite'
import { describe, test } from 'vite-plus/test'
import { kxed } from '../src/index.ts'
import { buildPwaPrecacheArtifacts, type PrecacheManifest } from '../src/pwa.ts'

describe('PWA precache manifest generation and SW injection', () => {
  test('generates precache-manifest.json and replaces self.__KXED_PRECACHE_MANIFEST in custom sw.js', async () => {
    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-pwa-precache-'))
    try {
      const webDir = path.join(tmp, 'dist/web')
      await fs.mkdir(path.join(webDir, 'assets'), { recursive: true })
      await fs.mkdir(path.join(webDir, 'debug'), { recursive: true })

      await fs.writeFile(path.join(webDir, 'index.html'), '<!doctype html><html></html>\n', 'utf8')
      await fs.writeFile(path.join(webDir, 'manifest.webmanifest'), '{"name":"App"}\n', 'utf8')
      await fs.writeFile(path.join(webDir, 'assets/app-1a2b3c4d.js'), 'console.log(1)\n', 'utf8')
      await fs.writeFile(path.join(webDir, 'assets/app-1a2b3c4d.js.map'), '{}\n', 'utf8')
      await fs.writeFile(path.join(webDir, 'debug/stats.json'), '{"ok":true}\n', 'utf8')
      await fs.writeFile(path.join(webDir, 'sw.js'), 'const PRECACHE = self.__KXED_PRECACHE_MANIFEST;\nself.addEventListener("install", () => {});\n', 'utf8')

      const result = await buildPwaPrecacheArtifacts({
        webDir,
        base: '/games/',
        swUrl: '/games/sw.js',
        manifestFile: 'precache-manifest.json',
        injectSw: true,
        injectionPoint: 'self.__KXED_PRECACHE_MANIFEST',
        exclude: ['debug'],
      })

      assert.equal(result.manifestPath, path.join(webDir, 'precache-manifest.json'))
      assert.equal(result.swInjectedPath, path.join(webDir, 'sw.js'))
      assert.equal(result.manifest.version.length, 16)
      assert.deepEqual(
        result.manifest.entries.map((entry) => entry.url),
        ['/games/assets/app-1a2b3c4d.js', '/games/index.html', '/games/manifest.webmanifest'],
      )

      const onDisk = JSON.parse(await fs.readFile(path.join(webDir, 'precache-manifest.json'), 'utf8')) as PrecacheManifest
      assert.deepEqual(onDisk, result.manifest)

      const swCode = await fs.readFile(path.join(webDir, 'sw.js'), 'utf8')
      assert.ok(!swCode.includes('self.__KXED_PRECACHE_MANIFEST'))
      assert.ok(swCode.includes(`const PRECACHE = ${JSON.stringify(result.manifest)};`))
    } finally {
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })

  test('prepends self.__KXED_PRECACHE_MANIFEST idempotently when sw.js has no placeholder and skips native targets', async () => {
    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-pwa-prepend-'))
    try {
      const webDir = path.join(tmp, 'dist/web')
      await fs.mkdir(webDir, { recursive: true })
      await fs.writeFile(path.join(webDir, 'index.html'), '<html></html>', 'utf8')
      await fs.writeFile(path.join(webDir, 'sw.js'), 'self.skipWaiting();\n', 'utf8')

      const plugin = kxed({
        backend: { mode: 'off' },
        pwa: { enabled: true },
      })
      const makeCfg = {
        command: 'build',
        root: tmp,
        cacheDir: path.join(tmp, '.vite'),
        base: '/',
        build: { ssr: false, outDir: 'dist/web' },
        server: { host: 'localhost' },
        logger: { info: () => undefined, warn: () => undefined, error: () => undefined },
      } as unknown as ResolvedConfig
      ;(plugin.configResolved as (c: ResolvedConfig) => void)(makeCfg)
      await (plugin.closeBundle as () => Promise<void>)()
      await (plugin.closeBundle as () => Promise<void>)()

      const swText = await fs.readFile(path.join(webDir, 'sw.js'), 'utf8')
      const matches = swText.match(/self\.__KXED_PRECACHE_MANIFEST =/g) ?? []
      assert.equal(matches.length, 1)
      assert.ok(swText.endsWith('self.skipWaiting();\n'))

      // 原生目标（tauri）构建不产出 precache-manifest.json
      const nativeWebDir = path.join(tmp, 'dist/native')
      await fs.mkdir(nativeWebDir, { recursive: true })
      await fs.writeFile(path.join(nativeWebDir, 'index.html'), '<html></html>', 'utf8')
      const nativePlugin = kxed({
        backend: { mode: 'off' },
        types: { target: 'tauri' },
        pwa: { enabled: true },
      })
      ;(nativePlugin.configResolved as (c: ResolvedConfig) => void)({
        ...makeCfg,
        build: { ssr: false, outDir: 'dist/native' },
      } as unknown as ResolvedConfig)
      await (nativePlugin.closeBundle as () => Promise<void>)()
      await assert.rejects(() => fs.stat(path.join(nativeWebDir, 'precache-manifest.json')))
    } finally {
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })
})
