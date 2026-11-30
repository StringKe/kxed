import fs from 'node:fs'
import path from 'node:path'
import type { Plugin, ResolvedConfig, UserConfig, ViteDevServer } from 'vite'
import { BackendSupervisor, createWatchFilter } from './backend.ts'
import { readCargoMetadata, runCargoBuild } from './build.ts'
import { checkContract, syncContract } from './contract.ts'
import { KXED_PLUGIN_REV, resolveOptions, type BackendMode, type KxedBackendOptions, type KxedDevOptions, type KxedPluginOptions, type KxedProxyOptions, type KxedTypesOptions, type KxedTypesToken, type ResolvedOptions, type TypesSource, type TypesTarget } from './options.ts'
import { OverlayReporter } from './overlay.ts'
import { buildProxyConfig, createReadinessMiddleware } from './proxy.ts'
import { pickFreePort, readAddrFile, toHttpUrl } from './ready.ts'
import { buildBackendEnv, validateConfig } from './safety.ts'

export { KXED_PLUGIN_REV, type BackendMode, type KxedBackendOptions, type KxedDevOptions, type KxedPluginOptions, type KxedProxyOptions, type KxedTypesOptions, type KxedTypesToken, type TypesSource, type TypesTarget }

export function kxed(rawOptions?: KxedPluginOptions): Plugin {
  let resolved: ResolvedOptions | null = null
  let skipped = false
  let allocatedPort: number | null = null
  let supervisor: BackendSupervisor | null = null
  let devServer: ViteDevServer | null = null
  let viteConfig: ResolvedConfig | null = null
  let cleanupRegistered = false

  return {
    name: 'kxed',

    async config(userConfig: UserConfig, env) {
      if (userConfig.build?.ssr) {
        skipped = true
        return
      }
      const root = path.resolve(userConfig.root ?? process.cwd())
      const cacheDir = path.resolve(root, userConfig.cacheDir ?? 'node_modules/.vite')
      const opts = resolveOptions(rawOptions, root, cacheDir)

      if (env.command !== 'serve' || opts.backend.mode === 'off') return

      let target: string | null = null
      if (env.isPreview || opts.backend.mode === 'attach') {
        target = await resolveAttachTarget(opts)
      } else {
        if (allocatedPort === null) {
          allocatedPort = opts.backend.port ?? (await pickFreePort('127.0.0.1'))
        }
        target = toHttpUrl(`127.0.0.1:${allocatedPort}`)
      }

      if (!target) return

      const proxy = buildProxyConfig(target, opts.proxy, userConfig.server?.proxy, {
        onUpgradeRequired: () => {
          void supervisor?.triggerContractSync()
        },
        onCrossSiteDenied: (url) => {
          viteConfig?.logger.warn(`[kxed] 收到 403 (${url})，请确认浏览器通过 Vite 地址访问而非直连后端`)
        },
      })

      if (env.isPreview) {
        return { preview: { proxy } }
      }
      return { server: { proxy } }
    },

    configResolved(config) {
      viteConfig = config
      const opts = resolveOptions(rawOptions, config.root, config.cacheDir)
      resolved = opts

      const preflight = validateConfig({
        command: config.command,
        isSsr: Boolean(config.build.ssr),
        base: config.base,
        serverHost: config.server.host,
        options: opts,
        env: process.env,
        platform: process.platform,
      })

      skipped = preflight.skip
      if (skipped) return

      for (const warning of preflight.warnings) {
        config.logger.warn(warning)
      }
      if (preflight.errors.length > 0) {
        throw new Error(preflight.errors.join('\n'))
      }
    },

    async configureServer(server) {
      if (skipped || !resolved) return
      devServer = server
      const opts = resolved

      if (opts.backend.mode === 'off') {
        if (opts.backend.bin) {
          const env = buildBackendEnv({ baseEnv: process.env, backendEnv: opts.backend.env, port: 0, addrFile: opts.backend.addrFile })
          await syncContract({
            binPath: opts.backend.bin,
            outPath: opts.types.out,
            source: opts.types.source,
            target: opts.types.target,
            desktop: opts.types.desktop,
            targetUrl: opts.backend.target,
            tokenEnv: opts.types.token?.env,
            env,
          }).catch((err: unknown) => {
            server.config.logger.warn(err instanceof Error ? err.message : String(err))
          })
        }
        return
      }

      if (opts.backend.mode === 'attach') return

      const port = allocatedPort ?? opts.backend.port ?? (await pickFreePort('127.0.0.1'))
      allocatedPort = port
      const overlay = new OverlayReporter(opts.dev.overlay)
      const sup = new BackendSupervisor({
        options: opts,
        port,
        overlay,
        getServer: () => devServer,
        log: (msg) => server.config.logger.info(msg),
        warn: (msg) => server.config.logger.warn(msg),
        error: (msg) => server.config.logger.error(msg),
      })
      supervisor = sup

      server.middlewares.use(
        createReadinessMiddleware({
          prefixes: opts.proxy.prefixes,
          isReady: () => sup.isReady(),
          waitForReady: (timeoutMs) => sup.waitForReady(timeoutMs),
          readyTimeout: opts.backend.readyTimeout,
        }),
      )

      // 仅添加具体子路径到 watcher，避免扫描整个 target/ 与 node_modules/。
      const extraWatchDirs = await collectWorkspaceWatchDirs(opts)
      const watchFilter = createWatchFilter({
        cwd: opts.backend.cwd,
        watch: opts.backend.watch,
        watchConfig: opts.backend.watchConfig,
        outPath: opts.types.out,
        extraWatchDirs,
      })

      const pathsToWatch = collectExistingPaths(opts.backend.cwd, [...opts.backend.watch, ...opts.backend.watchConfig, ...extraWatchDirs])
      if (pathsToWatch.length > 0) {
        server.watcher.add(pathsToWatch)
      }

      const onFsEvent = (changedPath: string) => {
        const kind = watchFilter(changedPath)
        if (kind) sup.onFileChange(kind)
      }
      server.watcher.on('change', onFsEvent)
      server.watcher.on('add', onFsEvent)
      server.watcher.on('unlink', onFsEvent)

      registerShutdownHooks(server, sup, () => {
        cleanupRegistered = false
      })
      sup.start()
    },

    async configurePreviewServer(server) {
      if (skipped || !resolved || resolved.backend.mode === 'off') return
      const target = await resolveAttachTarget(resolved)
      if (!target) {
        server.config.logger.warn(`[kxed] preview 模式未找到运行中的后端（请配置 backend.target 或确认 ${resolved.backend.addrFile} 存在），跳过代理`)
      }
    },

    async buildStart() {
      if (skipped || !resolved || !viteConfig) return
      if (viteConfig.command !== 'build' || !resolved.types.check) return

      const env = buildBackendEnv({ baseEnv: process.env, backendEnv: resolved.backend.env, port: 0, addrFile: resolved.backend.addrFile })
      let binPath = resolved.backend.bin
      if (!binPath) {
        const built = await runCargoBuild({
          cwd: resolved.backend.cwd,
          command: resolved.backend.build,
          pkg: resolved.backend.package,
          env,
        })
        binPath = built.executable
      }

      await checkContract({
        binPath,
        outPath: resolved.types.out,
        target: resolved.types.target,
        desktop: resolved.types.desktop,
        env,
      })
    },
  }

  function registerShutdownHooks(server: ViteDevServer, sup: BackendSupervisor, onDone: () => void): void {
    if (cleanupRegistered) return
    cleanupRegistered = true

    let stopped = false
    const stopOnce = () => {
      if (stopped) return
      stopped = true
      process.off('SIGINT', onSignal)
      process.off('SIGTERM', onSignal)
      process.off('exit', onExit)
      onDone()
      void sup.stop()
    }
    const onSignal = () => {
      void sup.stop()
    }
    const onExit = () => {
      sup.killSync()
    }

    server.httpServer?.once('close', stopOnce)
    process.once('SIGINT', onSignal)
    process.once('SIGTERM', onSignal)
    process.once('exit', onExit)
  }
}

async function resolveAttachTarget(opts: ResolvedOptions): Promise<string | null> {
  if (opts.backend.target) return toHttpUrl(opts.backend.target)
  const addr = await readAddrFile(opts.backend.addrFile)
  return addr ? toHttpUrl(addr.http) : null
}

async function collectWorkspaceWatchDirs(opts: ResolvedOptions): Promise<string[]> {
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

function collectExistingPaths(cwd: string, entries: readonly string[]): string[] {
  const unique = new Set<string>()
  for (const entry of entries) {
    const abs = path.resolve(cwd, entry)
    if (fs.existsSync(abs)) unique.add(abs)
  }
  return [...unique]
}
