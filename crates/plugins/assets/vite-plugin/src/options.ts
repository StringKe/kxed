import path from 'node:path'
import type { ProxyOptions } from 'vite'

export type BackendMode = 'spawn' | 'attach' | 'off'
export type TypesTarget = 'web' | 'desktop'
export type TypesSource = 'cli' | 'http'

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
  desktop?: string
  source?: TypesSource
  token?: KxedTypesToken
  check?: boolean
}

export interface KxedDevOptions {
  allowLan?: boolean
  overlay?: boolean
}

export interface KxedPluginOptions {
  backend?: KxedBackendOptions
  proxy?: KxedProxyOptions
  types?: KxedTypesOptions
  dev?: KxedDevOptions
}

// --- runtime ---

// 与当前 kxed 版本对齐，运行期通过 `<bin> vite plugin --rev` 核对漂移。
export const KXED_PLUGIN_REV = '0.0.17-alpha'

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
  desktop?: string
  source: TypesSource
  token?: KxedTypesToken
  check: boolean
}

export interface ResolvedDevOptions {
  allowLan: boolean
  overlay: boolean
}

export interface ResolvedOptions {
  backend: ResolvedBackendOptions
  proxy: ResolvedProxyOptions
  types: ResolvedTypesOptions
  dev: ResolvedDevOptions
}

export const DEFAULT_READY_TIMEOUT_MS = 600_000
export const DEFAULT_SHUTDOWN_TIMEOUT_MS = 20_000
export const DEFAULT_WATCH_PATHS = ['src', 'Cargo.toml', 'Cargo.lock', 'build.rs'] as const
export const DEFAULT_WATCH_CONFIG_PATHS = ['config', '.env'] as const
export const DEFAULT_PROXY_PREFIXES = ['/_rpc'] as const

export function resolveOptions(raw: KxedPluginOptions | undefined, viteRoot: string, cacheDir: string): ResolvedOptions {
  const b = raw?.backend
  const p = raw?.proxy
  const t = raw?.types
  const d = raw?.dev

  const cwd = path.resolve(viteRoot, b?.cwd ?? '..')
  const defaultAddrFile = path.resolve(cacheDir, 'kxed', 'addr.json')
  const addrFile = b?.addrFile ? path.resolve(viteRoot, b.addrFile) : defaultAddrFile
  const bin = b?.bin ? path.resolve(viteRoot, b.bin) : undefined
  const out = path.resolve(viteRoot, t?.out ?? 'src/kxed-rpc.ts')
  const desktop = t?.desktop ? path.resolve(viteRoot, t.desktop) : undefined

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
      desktop,
      source: t?.source ?? 'cli',
      token: t?.token ? { env: t.token.env } : undefined,
      check: t?.check ?? false,
    },
    dev: {
      allowLan: d?.allowLan ?? false,
      overlay: d?.overlay ?? true,
    },
  }
}
