import path from 'node:path'
import type { ProxyOptions } from 'vite'

export type BackendMode = 'spawn' | 'attach' | 'off'
export type TypesTarget = 'web' | 'desktop' | 'tauri' | 'capacitor' | 'webview' | 'nsh'
export type TypesSource = 'cli' | 'http'
export type KxedSsrCheckMode = boolean | 'static' | 'full'

export interface KxedBackendOptions {
  mode?: BackendMode
  cwd?: string
  package?: string
  bin?: string
  build?: string[]
  args?: string[]
  env?: Record<string, string>
  watch?: string[]
  watchConfig?: string[]
  port?: number
  addrFile?: string
  target?: string
  readyTimeout?: number
  shutdownTimeout?: number
}

export interface KxedProxyOptions {
  prefixes?: string[]
  timeout?: number
  extra?: Record<string, ProxyOptions>
}

export interface KxedTypesToken {
  env: string
}

export interface KxedTypesOptions {
  out?: string
  target?: TypesTarget
  /** 本地/宿主描述 JSON 路径（用于非 `web` 目标合并契约）。 */
  localDescribe?: string
  /** @deprecated 请改用 `localDescribe`（保留向后兼容别名）。 */
  desktop?: string
  source?: TypesSource
  token?: KxedTypesToken
  check?: boolean
}

export interface KxedDevOptions {
  allowLan?: boolean
  overlay?: boolean
}

export interface KxedSsrOptions {
  enabled?: boolean
  entry?: string
  outDir?: string
  fileName?: string
  watchCommand?: string[]
  check?: KxedSsrCheckMode
  checkCommand?: string[]
  onReload?: (ssrBundlePath: string, buildId: string) => void
}

export interface KxedDeliveryPackOptions {
  id: string
  dir: string
  version?: string
  build?: number
  minShellBuild?: number
  entry?: string
  permissions?: string[]
  connectSrc?: string[]
}

export interface KxedDeliveryOptions {
  enabled?: boolean
  outDir?: string
  webDir?: string
  build?: number
  version?: string
  minRuntime?: string
  excludeSwFiles?: string[]
  packs?: KxedDeliveryPackOptions[]
}

export interface KxedPwaPrecacheOptions {
  enabled?: boolean
  manifestFile?: string | false
  injectSw?: boolean
  injectionPoint?: string
  exclude?: string[]
}

export interface KxedPwaOptions {
  enabled?: boolean
  swUrl?: string
  precache?: boolean | KxedPwaPrecacheOptions
}

export interface KxedSafetyOptions {
  checkRelease?: boolean
  configPaths?: string[]
}

export interface KxedPluginOptions {
  backend?: KxedBackendOptions
  proxy?: KxedProxyOptions
  types?: KxedTypesOptions
  dev?: KxedDevOptions
  ssr?: KxedSsrOptions
  delivery?: KxedDeliveryOptions
  pwa?: KxedPwaOptions
  safety?: KxedSafetyOptions
}

// --- runtime ---

// 与当前 kxed 版本对齐，运行期通过 `<bin> vite plugin --rev` 核对漂移。
export const KXED_PLUGIN_REV = '0.0.19-alpha'

export interface ResolvedBackendOptions {
  mode: BackendMode
  cwd: string
  package?: string
  bin?: string
  build: string[]
  args: string[]
  env: Record<string, string>
  watch: string[]
  watchConfig: string[]
  port?: number
  addrFile: string
  target?: string
  readyTimeout: number
  shutdownTimeout: number
}

export interface ResolvedProxyOptions {
  prefixes: string[]
  timeout: number
  extra: Record<string, ProxyOptions>
}

export interface ResolvedTypesOptions {
  out: string
  target: TypesTarget
  localDescribe?: string
  desktop?: string
  source: TypesSource
  token?: KxedTypesToken
  check: boolean
}

export interface ResolvedDevOptions {
  allowLan: boolean
  overlay: boolean
}

export interface ResolvedSsrOptions {
  enabled: boolean
  entry: string
  outDir: string
  fileName: string
  watchCommand?: string[]
  check: KxedSsrCheckMode
  checkCommand?: string[]
  onReload?: (ssrBundlePath: string, buildId: string) => void
}

export interface ResolvedDeliveryPackOptions {
  id: string
  dir: string
  version: string
  build: number
  minShellBuild: number
  entry?: string
  permissions?: string[]
  connectSrc?: string[]
}

export interface ResolvedDeliveryOptions {
  enabled: boolean
  outDir: string
  webDir: string
  explicitWebDir: boolean
  build: number
  version: string
  minRuntime: string
  excludeSwFiles: string[]
  packs: ResolvedDeliveryPackOptions[]
}

export interface ResolvedPwaPrecacheOptions {
  enabled: boolean
  manifestFile: string | false
  injectSw: boolean
  injectionPoint: string
  exclude: string[]
}

export interface ResolvedPwaOptions {
  enabled: boolean
  swUrl: string
  precache: ResolvedPwaPrecacheOptions
}

export interface ResolvedSafetyOptions {
  checkRelease: boolean
  configPaths: string[]
}

export interface ResolvedOptions {
  backend: ResolvedBackendOptions
  proxy: ResolvedProxyOptions
  types: ResolvedTypesOptions
  dev: ResolvedDevOptions
  ssr: ResolvedSsrOptions
  delivery: ResolvedDeliveryOptions
  pwa: ResolvedPwaOptions
  safety: ResolvedSafetyOptions
}

export const DEFAULT_READY_TIMEOUT_MS = 600_000
export const DEFAULT_SHUTDOWN_TIMEOUT_MS = 20_000
export const DEFAULT_WATCH_PATHS = ['src', 'Cargo.toml', 'Cargo.lock', 'build.rs'] as const
export const DEFAULT_WATCH_CONFIG_PATHS = ['config', '.env'] as const
export const DEFAULT_PROXY_PREFIXES = ['/_rpc'] as const
export const DEFAULT_EXCLUDE_SW_FILES = ['sw.js'] as const

export function isNativeTarget(target: TypesTarget): boolean {
  return target === 'tauri' || target === 'capacitor' || target === 'webview' || target === 'desktop'
}

export function isServiceWorkerAllowed(command: 'serve' | 'build', target: TypesTarget, pwaEnabled: boolean): boolean {
  return pwaEnabled && command === 'build' && !isNativeTarget(target)
}

export function resolveOptions(raw: KxedPluginOptions | undefined, viteRoot: string, cacheDir: string): ResolvedOptions {
  const b = raw?.backend
  const p = raw?.proxy
  const t = raw?.types
  const d = raw?.dev
  const s = raw?.ssr
  const del = raw?.delivery
  const pwa = raw?.pwa
  const saf = raw?.safety

  const cwd = path.resolve(viteRoot, b?.cwd ?? '..')
  const defaultAddrFile = path.resolve(cacheDir, 'kxed', 'addr.json')
  const addrFile = b?.addrFile ? path.resolve(viteRoot, b.addrFile) : defaultAddrFile
  const bin = b?.bin ? path.resolve(viteRoot, b.bin) : undefined
  const out = path.resolve(viteRoot, t?.out ?? 'src/kxed-rpc.ts')
  const rawLocalDescribe = t?.localDescribe ?? t?.desktop
  const localDescribe = rawLocalDescribe ? path.resolve(viteRoot, rawLocalDescribe) : undefined

  const ssrEntry = path.resolve(viteRoot, s?.entry ?? 'src/entry-server.tsx')
  const ssrOutDir = path.resolve(viteRoot, s?.outDir ?? 'dist/server')
  const ssrFileName = s?.fileName ?? 'ssr.js'

  const deliveryBuild = del?.build ?? 1
  const deliveryVersion = del?.version ?? '0.1.0'
  const deliveryOutDir = path.resolve(viteRoot, del?.outDir ?? 'dist/delivery')
  const deliveryWebDir = path.resolve(viteRoot, del?.webDir ?? 'dist/web')

  return {
    backend: {
      mode: b?.mode ?? 'spawn',
      cwd,
      package: b?.package,
      bin,
      build: b?.build ? [...b.build] : ['cargo', 'build'],
      args: b?.args ? [...b.args] : ['serve'],
      env: b?.env ? { ...b.env } : {},
      watch: b?.watch ? [...b.watch] : [...DEFAULT_WATCH_PATHS],
      watchConfig: b?.watchConfig ? [...b.watchConfig] : [...DEFAULT_WATCH_CONFIG_PATHS],
      port: b?.port,
      addrFile,
      target: b?.target,
      readyTimeout: b?.readyTimeout ?? DEFAULT_READY_TIMEOUT_MS,
      shutdownTimeout: b?.shutdownTimeout ?? DEFAULT_SHUTDOWN_TIMEOUT_MS,
    },
    proxy: {
      prefixes: p?.prefixes ? [...p.prefixes] : [...DEFAULT_PROXY_PREFIXES],
      timeout: p?.timeout ?? 0,
      extra: p?.extra ? { ...p.extra } : {},
    },
    types: {
      out,
      target: t?.target ?? 'web',
      localDescribe,
      desktop: localDescribe,
      source: t?.source ?? 'cli',
      token: t?.token ? { env: t.token.env } : undefined,
      check: t?.check ?? false,
    },
    dev: {
      allowLan: d?.allowLan ?? false,
      overlay: d?.overlay ?? true,
    },
    ssr: {
      enabled: s?.enabled ?? false,
      entry: ssrEntry,
      outDir: ssrOutDir,
      fileName: ssrFileName,
      watchCommand: s?.watchCommand ? [...s.watchCommand] : undefined,
      check: s?.check ?? true,
      checkCommand: s?.checkCommand ? [...s.checkCommand] : undefined,
      onReload: s?.onReload,
    },
    delivery: {
      enabled: del?.enabled ?? false,
      outDir: deliveryOutDir,
      webDir: deliveryWebDir,
      explicitWebDir: Boolean(del?.webDir),
      build: deliveryBuild,
      version: deliveryVersion,
      minRuntime: del?.minRuntime ?? deliveryVersion,
      excludeSwFiles: del?.excludeSwFiles ? [...del.excludeSwFiles] : [...DEFAULT_EXCLUDE_SW_FILES],
      packs: (del?.packs ?? []).map((pack) => ({
        id: pack.id,
        dir: path.resolve(viteRoot, pack.dir),
        version: pack.version ?? deliveryVersion,
        build: pack.build ?? deliveryBuild,
        minShellBuild: pack.minShellBuild ?? deliveryBuild,
        entry: pack.entry,
        permissions: pack.permissions ? [...pack.permissions] : undefined,
        connectSrc: pack.connectSrc ? [...pack.connectSrc] : undefined,
      })),
    },
    pwa: {
      enabled: pwa?.enabled ?? false,
      swUrl: pwa?.swUrl ?? '/sw.js',
      precache: {
        enabled: typeof pwa?.precache === 'boolean' ? pwa.precache : (pwa?.precache?.enabled ?? pwa?.enabled ?? false),
        manifestFile: (typeof pwa?.precache === 'object' ? pwa.precache.manifestFile : undefined) ?? 'precache-manifest.json',
        injectSw: (typeof pwa?.precache === 'object' ? pwa.precache.injectSw : undefined) ?? true,
        injectionPoint: (typeof pwa?.precache === 'object' ? pwa.precache.injectionPoint : undefined) ?? 'self.__KXED_PRECACHE_MANIFEST',
        exclude: typeof pwa?.precache === 'object' && pwa.precache.exclude ? [...pwa.precache.exclude] : [],
      },
    },
    safety: {
      checkRelease: saf?.checkRelease ?? false,
      configPaths: (saf?.configPaths ?? []).map((item) => path.resolve(viteRoot, item)),
    },
  }
}
