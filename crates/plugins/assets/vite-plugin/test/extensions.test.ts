import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import type { ResolvedConfig } from 'vite'
import { describe, test } from 'vite-plus/test'
import { buildDeliveryArtifacts } from '../src/delivery.ts'
import { handleCloseBundle } from '../src/hooks.ts'
import { kxed } from '../src/index.ts'
import { isNativeTarget, isServiceWorkerAllowed, resolveOptions, type TypesTarget } from '../src/options.ts'
import { validateReleaseArtifactsOnDisk, validateReleaseHostConfig, validateNativeBundleArtifacts } from '../src/safety.ts'
import { runSsrOfflineCheck, scanSsrForbiddenImports, SsrWatchSupervisor } from '../src/ssr.ts'
import { OverlayReporter } from '../src/overlay.ts'

function readZipEntryNames(zipBuf: Buffer): string[] {
  const names: string[] = []
  let offset = 0
  while (offset + 30 <= zipBuf.length) {
    const sig = zipBuf.readUInt32LE(offset)
    if (sig !== 0x04034b50) break
    const compressedSize = zipBuf.readUInt32LE(offset + 18)
    const nameLen = zipBuf.readUInt16LE(offset + 26)
    const extraLen = zipBuf.readUInt16LE(offset + 28)
    const nameStart = offset + 30
    names.push(zipBuf.subarray(nameStart, nameStart + nameLen).toString('utf8'))
    offset = nameStart + nameLen + extraLen + compressedSize
  }
  return names
}

describe('kxed-vite 5 extensions: targets, ssr, delivery, pwa, and release safety', () => {
  test('(a) types.target supports multi-target and localDescribe with desktop compatibility alias', () => {
    const targets: TypesTarget[] = ['web', 'desktop', 'tauri', 'capacitor', 'webview', 'nsh']
    for (const target of targets) {
      const resolved = resolveOptions({ types: { target, localDescribe: 'local.json' } }, '/tmp/app/web', '/tmp/app/web/.vite')
      assert.equal(resolved.types.target, target)
      assert.equal(resolved.types.localDescribe, '/tmp/app/web/local.json')
      assert.equal(resolved.types.desktop, '/tmp/app/web/local.json')
    }

    const legacyAlias = resolveOptions({ types: { target: 'desktop', desktop: 'legacy-desktop.json' } }, '/tmp/app/web', '/tmp/app/web/.vite')
    assert.equal(legacyAlias.types.localDescribe, '/tmp/app/web/legacy-desktop.json')
    assert.equal(legacyAlias.types.desktop, '/tmp/app/web/legacy-desktop.json')
  })

  test('(b) SSR scanner rejects Node/system imports, writes build-id, and invokes offline checkCommand', async () => {
    const badCode = `import fs from 'node:fs'\nconst net = require('net')\nexport async function render() { return { html: '' } }\n`
    assert.deepEqual(scanSsrForbiddenImports(badCode), ['net', 'node:fs'])

    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-ssr-check-'))
    try {
      const serverDir = path.join(tmp, 'dist/server')
      const webDir = path.join(tmp, 'dist/web')
      await fs.mkdir(serverDir, { recursive: true })
      await fs.mkdir(webDir, { recursive: true })
      await fs.writeFile(path.join(webDir, 'index.html'), '<!doctype html><html></html>\n', 'utf8')

      const badSsr = path.join(serverDir, 'bad-ssr.js')
      await fs.writeFile(badSsr, badCode, 'utf8')
      await assert.rejects(() => runSsrOfflineCheck({ ssrBundlePath: badSsr, outDir: serverDir, check: true, cwd: tmp, env: {} }), /node:fs/)

      const goodSsr = path.join(serverDir, 'ssr.js')
      await fs.writeFile(goodSsr, `export async function render(req) { return { html: '<h1>' + req.url + '</h1>' } }\n`, 'utf8')

      const info = await runSsrOfflineCheck({
        ssrBundlePath: goodSsr,
        outDir: serverDir,
        webDir,
        check: 'full',
        checkCommand: [process.execPath, '-e', 'process.exit(process.argv[1].endsWith("ssr.js") ? 0 : 1)'],
        cwd: tmp,
        env: {},
      })
      assert.equal(info.buildId.length, 16)
      const buildIdJson = JSON.parse(await fs.readFile(path.join(serverDir, 'build-id'), 'utf8')) as { buildId: string; ssrSha256: string; files: Record<string, string> }
      assert.equal(buildIdJson.buildId, info.buildId)
      assert.equal(buildIdJson.ssrSha256, info.ssrSha256)
      assert.ok(buildIdJson.files['web/index.html'])

      await assert.rejects(
        () =>
          runSsrOfflineCheck({
            ssrBundlePath: goodSsr,
            outDir: serverDir,
            check: 'full',
            checkCommand: [process.execPath, '-e', 'console.error("quickjs smoke failed"); process.exit(2)'],
            cwd: tmp,
            env: {},
          }),
        /quickjs smoke failed/,
      )
    } finally {
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })

  test('(c) delivery builds asset-manifest.json, strips sw.js from bundle.kxpkg.zip, and emits packs/<id>', async () => {
    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-delivery-'))
    try {
      const webDir = path.join(tmp, 'dist/web')
      const outDir = path.join(tmp, 'dist/delivery')
      const packDir = path.join(tmp, 'packs/mini-game')
      await fs.mkdir(path.join(webDir, 'assets'), { recursive: true })
      await fs.mkdir(packDir, { recursive: true })

      await fs.writeFile(path.join(webDir, 'index.html'), '<!doctype html><html><body>hi</body></html>\n', 'utf8')
      await fs.writeFile(path.join(webDir, 'sw.js'), 'self.addEventListener("fetch", () => {})', 'utf8')
      await fs.writeFile(path.join(webDir, 'assets/main.abc123.js'), 'console.log("ok")', 'utf8')
      await fs.writeFile(path.join(packDir, 'index.html'), '<div>game</div>', 'utf8')
      await fs.writeFile(path.join(packDir, 'sw.js'), '// should be stripped', 'utf8')

      const result = await buildDeliveryArtifacts({
        webDir,
        outDir,
        build: 42,
        version: '1.2.0',
        minRuntime: '1.0.0',
        excludeSwFiles: ['sw.js'],
        packs: [
          {
            id: 'mini-game',
            dir: packDir,
            version: '1.2.0',
            build: 42,
            minShellBuild: 40,
            entry: 'index.html',
            permissions: ['auth.profile_readonly'],
            connectSrc: ['https://game.example.com'],
          },
        ],
      })

      assert.deepEqual(result.strippedFiles, ['sw.js'])
      assert.deepEqual(
        result.assetManifest.files.map((f) => f.path),
        ['assets/main.abc123.js', 'index.html'],
      )
      assert.equal(result.bundleManifest.build, 42)
      assert.equal(result.bundleManifest.min_runtime, '1.0.0')

      const zipBuf = await fs.readFile(result.bundlePath)
      const zipEntries = readZipEntryNames(zipBuf)
      assert.deepEqual(zipEntries, ['asset-manifest.json', 'assets/main.abc123.js', 'index.html'])
      assert.ok(!zipEntries.includes('sw.js'))

      assert.equal(result.packs.length, 1)
      const packZipEntries = readZipEntryNames(await fs.readFile(result.packs[0].packPath))
      assert.deepEqual(packZipEntries, ['index.html'])
      assert.deepEqual(result.packs[0].manifest.permissions, ['auth.profile_readonly'])
      assert.equal(result.packs[0].manifest.min_shell_build, 40)
    } finally {
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })

  test('(d) pwa disables SW registration in vite dev and tauri/capacitor/webview targets', () => {
    assert.equal(isNativeTarget('tauri'), true)
    assert.equal(isNativeTarget('capacitor'), true)
    assert.equal(isNativeTarget('webview'), true)
    assert.equal(isNativeTarget('desktop'), true)
    assert.equal(isNativeTarget('web'), false)
    assert.equal(isNativeTarget('nsh'), false)

    assert.equal(isServiceWorkerAllowed('serve', 'web', true), false)
    assert.equal(isServiceWorkerAllowed('build', 'tauri', true), false)
    assert.equal(isServiceWorkerAllowed('build', 'capacitor', true), false)
    assert.equal(isServiceWorkerAllowed('build', 'webview', true), false)
    assert.equal(isServiceWorkerAllowed('build', 'desktop', true), false)
    assert.equal(isServiceWorkerAllowed('build', 'web', false), false)
    assert.equal(isServiceWorkerAllowed('build', 'web', true), true)

    const plugin = kxed({ backend: { mode: 'off' }, types: { target: 'capacitor' }, pwa: { enabled: true } })
    const configResolved = plugin.configResolved as (config: ResolvedConfig) => void
    configResolved({
      command: 'build',
      root: '/tmp/web',
      cacheDir: '/tmp/web/.vite',
      base: '/',
      build: { ssr: false },
      server: { host: 'localhost' },
      logger: { info: () => undefined, warn: () => undefined, error: () => undefined },
    } as unknown as ResolvedConfig)

    const resolveId = plugin.resolveId as (id: string) => string | undefined
    const load = plugin.load as (id: string) => string | undefined
    const resolvedId = resolveId('virtual:kxed-pwa')
    assert.ok(resolvedId)
    const code = load(resolvedId!) ?? ''
    assert.match(code, /export const swAllowed = false/)
  })

  test('(e) closeBundle enforces native release safety and executes delivery packaging', async () => {
    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-closebundle-'))
    try {
      const webDir = path.join(tmp, 'dist/web')
      await fs.mkdir(webDir, { recursive: true })
      await fs.writeFile(path.join(webDir, 'index.html'), '<html></html>', 'utf8')
      await fs.writeFile(path.join(webDir, 'sw.js'), '// forbidden in native', 'utf8')

      const diskErrors = await validateReleaseArtifactsOnDisk({
        target: 'webview',
        webDir,
        configPaths: [],
        rootDir: tmp,
      })
      assert.ok(diskErrors.some((e) => e.includes('sw.js')))

      await fs.unlink(path.join(webDir, 'sw.js'))
      const plugin = kxed({
        backend: { mode: 'off' },
        types: { target: 'tauri' },
        delivery: { enabled: true, build: 7, version: '0.2.0', minRuntime: '0.1.0' },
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

      const bundleJson = JSON.parse(await fs.readFile(path.join(tmp, 'dist/delivery/bundle.json'), 'utf8')) as { build: number; sha256: string }
      assert.equal(bundleJson.build, 7)
      assert.equal(bundleJson.sha256.length, 64)
    } finally {
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })
})

describe('audit gaps: SSR watch reload, pack traversal guard, nested server.url and optional-chaining SW', () => {
  test('SsrWatchSupervisor rebuilds ssr.js, updates build-id, and emits kxed:ssr-reload', async () => {
    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-ssr-watch-'))
    const ssrOutDir = path.join(tmp, 'dist/server')
    await fs.mkdir(ssrOutDir, { recursive: true })
    const ssrBundle = path.join(ssrOutDir, 'ssr.js')

    const reloaded: { bundlePath: string; buildId: string }[] = []
    const wsSent: unknown[] = []
    const script = `const fs = require('fs'); fs.writeFileSync(${JSON.stringify(ssrBundle)}, "export async function render(){ return { html: 'ok' } }\\n"); setInterval(() => {}, 1000);`

    const resolved = resolveOptions(
      {
        ssr: {
          enabled: true,
          outDir: ssrOutDir,
          fileName: 'ssr.js',
          watchCommand: [process.execPath, '-e', script],
          onReload: (bundlePath, buildId) => reloaded.push({ bundlePath, buildId }),
        },
      },
      tmp,
      path.join(tmp, '.vite'),
    )
    const sup = new SsrWatchSupervisor({
      root: tmp,
      ssr: resolved.ssr,
      overlay: new OverlayReporter(false),
      getServer: () => ({ ws: { send: (msg: unknown) => wsSent.push(msg) } }) as never,
      log: () => undefined,
      warn: () => undefined,
      error: () => undefined,
    })

    try {
      sup.start()
      const deadline = Date.now() + 3000
      while (reloaded.length === 0 && Date.now() < deadline) {
        await new Promise((r) => setTimeout(r, 30))
      }
      assert.equal(reloaded.length, 1)
      assert.equal(reloaded[0].bundlePath, ssrBundle)
      const buildIdRaw = await fs.readFile(path.join(ssrOutDir, 'build-id'), 'utf8')
      assert.ok(buildIdRaw.includes(reloaded[0].buildId))
      assert.ok(wsSent.some((ev) => (ev as { event?: string }).event === 'kxed:ssr-reload'))
    } finally {
      await sup.stop()
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })

  test('delivery rejects traversal pack.id and safety catches nested server.url + optional chaining SW', async () => {
    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-safety-edge-'))
    try {
      const webDir = path.join(tmp, 'web')
      await fs.mkdir(webDir, { recursive: true })
      await fs.writeFile(path.join(webDir, 'index.html'), '<html></html>', 'utf8')
      await assert.rejects(
        () =>
          buildDeliveryArtifacts({
            webDir,
            outDir: path.join(tmp, 'delivery'),
            build: 1,
            version: '0.1.0',
            minRuntime: '0.1.0',
            packs: [{ id: '../escape', dir: webDir, version: '0.1.0', build: 1, minShellBuild: 1 }],
          }),
        /非法 delivery pack\.id/,
      )

      const nestedErrors: string[] = []
      validateReleaseHostConfig('capacitor.config.ts', `export default { server: { proxy: { target: 'x' }, url: 'http://192.168.1.9:5173' } }`, nestedErrors)
      assert.ok(nestedErrors.some((e) => e.includes('server.url')))

      const cleanErrors: string[] = []
      validateReleaseHostConfig('capacitor.config.ts', `export default { server: { androidScheme: 'https' }, api: { url: 'https://api.example.com' } }`, cleanErrors)
      assert.equal(cleanErrors.length, 0)

      const swErrors: string[] = []
      validateNativeBundleArtifacts('webview', ['index.html'], ['navigator.serviceWorker?.register("/sw.js")'], swErrors)
      assert.ok(swErrors.some((e) => e.includes('serviceWorker.register')))
    } finally {
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })

  test('handleCloseBundle 要求检查而缺 SSR 入口时直接报错，自定义入口名时写入清单 entry 并执行检查', async () => {
    const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-vite-ssr-entry-'))
    try {
      await fs.mkdir(path.join(tmp, 'dist/server'), { recursive: true })
      await fs.mkdir(path.join(tmp, 'dist/web'), { recursive: true })
      await fs.writeFile(path.join(tmp, 'dist/web/index.html'), '<html><body></body></html>', 'utf8')
      await fs.writeFile(path.join(tmp, 'dist/server/entry.js'), "export function render() { return { html: '<p>hi</p>' } }", 'utf8')

      const missingOpts = resolveOptions(
        {
          backend: { cwd: tmp },
          ssr: {
            fileName: 'ssr.js',
            check: 'full',
            checkCommand: [process.execPath, '-e', "require('node:fs').writeFileSync('called', 'yes')"],
          },
        },
        tmp,
        tmp,
      )
      await assert.rejects(
        () => handleCloseBundle(missingOpts, { root: tmp, build: { outDir: 'dist/server', ssr: true } } as unknown as ResolvedConfig),
        /未找到预期的 SSR 入口产物/,
      )

      const customOpts = resolveOptions(
        {
          backend: { cwd: tmp },
          ssr: {
            fileName: 'entry.js',
            check: 'full',
            checkCommand: [process.execPath, '-e', "require('node:fs').writeFileSync('called', 'yes')"],
          },
        },
        tmp,
        tmp,
      )
      await handleCloseBundle(customOpts, { root: tmp, build: { outDir: 'dist/server', ssr: true } } as unknown as ResolvedConfig)
      const manifest = JSON.parse(await fs.readFile(path.join(tmp, 'dist/server/build-id'), 'utf8')) as {
        entry?: string
        files: Record<string, string>
      }
      assert.equal(manifest.entry, 'server/entry.js')
      assert.ok('server/entry.js' in manifest.files)
      assert.equal(await fs.readFile(path.join(tmp, 'called'), 'utf8'), 'yes')
    } finally {
      await fs.rm(tmp, { recursive: true, force: true })
    }
  })
})
