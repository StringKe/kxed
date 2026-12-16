import path from 'node:path'
import type { Plugin, ResolvedConfig, UserConfig, ViteDevServer } from 'vite'
import { BackendSupervisor, createWatchFilter } from './backend.ts'
import { runCargoBuild } from './build.ts'
import { checkContract, syncContract } from './contract.ts'
import { bindShutdownHooks, collectExistingPaths, collectWorkspaceWatchDirs, handleCloseBundle, resolveAttachTarget } from './hooks.ts'
import {
  KXED_PLUGIN_REV,
  resolveOptions,
  type BackendMode,
  type KxedBackendOptions,
  type KxedDeliveryOptions,
  type KxedDeliveryPackOptions,
  type KxedDevOptions,
  type KxedPluginOptions,
  type KxedProxyOptions,
  type KxedPwaOptions,
  type KxedPwaPrecacheOptions,
  type KxedSafetyOptions,
  type KxedSsrCheckMode,
  type KxedSsrOptions,
  type KxedTypesOptions,
  type KxedTypesToken,
  type ResolvedOptions,
  type TypesSource,
  type TypesTarget,
} from './options.ts'
import { OverlayReporter } from './overlay.ts'
import { buildProxyConfig, createReadinessMiddleware } from './proxy.ts'
import { buildVirtualPwaModule, createDevSwMiddleware, RESOLVED_VIRTUAL_PWA_ID, VIRTUAL_PWA_ID } from './pwa.ts'
import { pickFreePort, toHttpUrl } from './ready.ts'
import { buildBackendEnv, validateConfig } from './safety.ts'
import { SSR_CHILD_ENV_KEY, SsrWatchSupervisor } from './ssr.ts'

export {
  KXED_PLUGIN_REV,
  type BackendMode,
  type KxedBackendOptions,
  type KxedDeliveryOptions,
  type KxedDeliveryPackOptions,
  type KxedDevOptions,
  type KxedPluginOptions,
  type KxedProxyOptions,
  type KxedPwaOptions,
  type KxedPwaPrecacheOptions,
  type KxedSafetyOptions,
  type KxedSsrCheckMode,
  type KxedSsrOptions,
  type KxedTypesOptions,
  type KxedTypesToken,
  type TypesSource,
  type TypesTarget,
}

export function kxed(rawOptions?: KxedPluginOptions): Plugin {
  let resolved: ResolvedOptions | null = null
  let skipped = false
  let allocatedPort: number | null = null
  let supervisor: BackendSupervisor | null = null
  let devServer: ViteDevServer | null = null
  let viteConfig: ResolvedConfig | null = null
  let cleanupRegistered = false

  const registerHooks = (server: ViteDevServer, sup: BackendSupervisor | null, ssrSup: SsrWatchSupervisor | null) => {
    if (cleanupRegistered) return
    cleanupRegistered = true
    bindShutdownHooks(server, sup, ssrSup, () => {
      cleanupRegistered = false
    })
  }

  return {
    name: 'kxed',

    resolveId(id) {
      if (id === VIRTUAL_PWA_ID) return RESOLVED_VIRTUAL_PWA_ID
    },

    load(id) {
      if (id !== RESOLVED_VIRTUAL_PWA_ID) return
      return buildVirtualPwaModule(viteConfig?.command ?? 'build', resolved)
    },

    async config(userConfig: UserConfig, env) {
      const root = path.resolve(userConfig.root ?? process.cwd())
      const cacheDir = path.resolve(root, userConfig.cacheDir ?? 'node_modules/.vite')
      const opts = resolveOptions(rawOptions, root, cacheDir)

      if (userConfig.build?.ssr || env.command !== 'serve' || opts.backend.mode === 'off') return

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

      return env.isPreview ? { preview: { proxy } } : { server: { proxy } }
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
      const overlay = new OverlayReporter(opts.dev.overlay)

      if (opts.pwa.enabled) {
        server.middlewares.use(createDevSwMiddleware(opts.pwa.swUrl))
      }

      const ssrSup =
        opts.ssr.enabled && process.env[SSR_CHILD_ENV_KEY] !== '1'
          ? new SsrWatchSupervisor({
              root: server.config.root,
              ssr: opts.ssr,
              webDir: opts.delivery.webDir,
              overlay,
              getServer: () => devServer,
              log: (msg) => server.config.logger.info(msg),
              warn: (msg) => server.config.logger.warn(msg),
              error: (msg) => server.config.logger.error(msg),
            })
          : null

      if (opts.backend.mode === 'off') {
        if (opts.backend.bin) {
          const env = buildBackendEnv({ baseEnv: process.env, backendEnv: opts.backend.env, port: 0, addrFile: opts.backend.addrFile })
          await syncContract({
            binPath: opts.backend.bin,
            outPath: opts.types.out,
            source: opts.types.source,
            target: opts.types.target,
            localDescribe: opts.types.localDescribe,
            desktop: opts.types.desktop,
            targetUrl: opts.backend.target,
            tokenEnv: opts.types.token?.env,
            env,
          }).catch((err: unknown) => {
            server.config.logger.warn(err instanceof Error ? err.message : String(err))
          })
        }
        if (ssrSup) {
          registerHooks(server, null, ssrSup)
          ssrSup.start()
        }
        return
      }

      if (opts.backend.mode === 'attach') {
        if (ssrSup) {
          registerHooks(server, null, ssrSup)
          ssrSup.start()
        }
        return
      }

      const port = allocatedPort ?? opts.backend.port ?? (await pickFreePort('127.0.0.1'))
      allocatedPort = port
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

      registerHooks(server, sup, ssrSup)
      sup.start()
      ssrSup?.start()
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
      if (viteConfig.command !== 'build' || viteConfig.build.ssr || !resolved.types.check) return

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
        localDescribe: resolved.types.localDescribe,
        desktop: resolved.types.desktop,
        env,
      })
    },

    async closeBundle() {
      if (skipped || !resolved || !viteConfig || viteConfig.command !== 'build') return
      await handleCloseBundle(resolved, viteConfig)
    },
  }
}
