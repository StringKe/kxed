import fs from 'node:fs'
import path from 'node:path'
import type { ResolvedConfig, ViteDevServer } from 'vite'
import type { BackendSupervisor } from './backend.ts'
import { readCargoMetadata } from './build.ts'
import { buildDeliveryArtifacts } from './delivery.ts'
import { isNativeTarget, isServiceWorkerAllowed, type ResolvedOptions } from './options.ts'
import { buildPwaPrecacheArtifacts } from './pwa.ts'
import { readAddrFile, toHttpUrl } from './ready.ts'
import { buildBackendEnv, validateReleaseArtifactsOnDisk } from './safety.ts'
import { runSsrOfflineCheck, type SsrWatchSupervisor } from './ssr.ts'

export async function resolveAttachTarget(opts: ResolvedOptions): Promise<string | null> {
  if (opts.backend.target) return toHttpUrl(opts.backend.target)
  const addr = await readAddrFile(opts.backend.addrFile)
  return addr ? toHttpUrl(addr.http) : null
}

export async function collectWorkspaceWatchDirs(opts: ResolvedOptions): Promise<string[]> {
  if (opts.backend.bin) return []
  const env = buildBackendEnv({ baseEnv: process.env, backendEnv: opts.backend.env, port: 0, addrFile: opts.backend.addrFile })
  const meta = await readCargoMetadata(opts.backend.cwd, env)
  if (!meta) return []
  const dirs: string[] = []
  for (const dir of meta.memberDirs) {
    dirs.push(path.join(dir, 'src'), path.join(dir, 'Cargo.toml'), path.join(dir, 'build.rs'))
  }
  return dirs
}

export function collectExistingPaths(cwd: string, entries: readonly string[]): string[] {
  const unique = new Set<string>()
  for (const entry of entries) {
    const abs = path.resolve(cwd, entry)
    if (fs.existsSync(abs)) unique.add(abs)
  }
  return [...unique]
}

export function bindShutdownHooks(server: ViteDevServer, sup: BackendSupervisor | null, ssrSup: SsrWatchSupervisor | null, onDone: () => void): void {
  let stopped = false
  const stopOnce = () => {
    if (stopped) return
    stopped = true
    process.off('SIGINT', onSignal)
    process.off('SIGTERM', onSignal)
    process.off('exit', onExit)
    onDone()
    void sup?.stop()
    void ssrSup?.stop()
  }
  const onSignal = () => {
    void sup?.stop()
    void ssrSup?.stop()
  }
  const onExit = () => {
    sup?.killSync()
    ssrSup?.killSync()
  }

  server.httpServer?.once('close', stopOnce)
  process.once('SIGINT', onSignal)
  process.once('SIGTERM', onSignal)
  process.once('exit', onExit)
}

export async function handleCloseBundle(resolved: ResolvedOptions, viteConfig: ResolvedConfig): Promise<void> {
  if (viteConfig.build.ssr) {
    const configuredBundle = path.join(resolved.ssr.outDir, resolved.ssr.fileName)
    const fallbackDir = path.resolve(viteConfig.root, viteConfig.build.outDir)
    const fallbackBundle = path.join(fallbackDir, resolved.ssr.fileName)
    const ssrBundlePath = fs.existsSync(configuredBundle) ? configuredBundle : fs.existsSync(fallbackBundle) ? fallbackBundle : null
    if (!ssrBundlePath) {
      if (resolved.ssr.enabled || resolved.ssr.check === 'full' || resolved.ssr.check === 'static') {
        throw new Error(`[kxed] 未找到预期的 SSR 入口产物（已检查 ${configuredBundle} 与 ${fallbackBundle}），请核对 ssr.fileName 与构建输出文件名`)
      }
      return
    }

    const env = buildBackendEnv({ baseEnv: process.env, backendEnv: resolved.backend.env, port: 0, addrFile: resolved.backend.addrFile })
    const webDir = resolved.delivery.explicitWebDir ? resolved.delivery.webDir : path.resolve(viteConfig.root, 'dist/web')
    await runSsrOfflineCheck({
      ssrBundlePath,
      outDir: path.dirname(ssrBundlePath),
      webDir: fs.existsSync(webDir) ? webDir : undefined,
      check: resolved.ssr.check,
      checkCommand: resolved.ssr.checkCommand,
      binPath: resolved.backend.bin,
      cwd: resolved.backend.cwd,
      env,
    })
    return
  }

  const webDir = resolved.delivery.explicitWebDir ? resolved.delivery.webDir : path.resolve(viteConfig.root, viteConfig.build.outDir)
  if (!fs.existsSync(webDir)) return

  if (isNativeTarget(resolved.types.target) || resolved.safety.checkRelease || resolved.safety.configPaths.length > 0) {
    const errors = await validateReleaseArtifactsOnDisk({
      target: resolved.types.target,
      webDir,
      configPaths: resolved.safety.configPaths,
      rootDir: viteConfig.root,
    })
    if (errors.length > 0) {
      throw new Error(errors.join('\n'))
    }
  }

  if (isServiceWorkerAllowed('build', resolved.types.target, resolved.pwa.enabled) && resolved.pwa.precache.enabled) {
    await buildPwaPrecacheArtifacts({
      webDir,
      base: viteConfig.base,
      swUrl: resolved.pwa.swUrl,
      manifestFile: resolved.pwa.precache.manifestFile,
      injectSw: resolved.pwa.precache.injectSw,
      injectionPoint: resolved.pwa.precache.injectionPoint,
      exclude: resolved.pwa.precache.exclude,
    })
  }

  if (resolved.delivery.enabled) {
    await buildDeliveryArtifacts({
      webDir,
      outDir: resolved.delivery.outDir,
      build: resolved.delivery.build,
      version: resolved.delivery.version,
      minRuntime: resolved.delivery.minRuntime,
      excludeSwFiles: resolved.delivery.excludeSwFiles,
      packs: resolved.delivery.packs,
    })
  }
}
