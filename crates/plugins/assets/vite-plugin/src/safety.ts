import fs from 'node:fs/promises'
import path from 'node:path'
import { isNativeTarget, type ResolvedOptions, type TypesTarget } from './options.ts'

// 插件仅允许注入这四项环境变量，绝不修改任何 security.* 配置。
export const INJECTED_ENV_KEYS = new Set(['KXED__SERVER__HTTP__BIND', 'KXED__SERVER__ADDR_FILE', 'KXED__SERVER__SHUTDOWN__DRAIN_DELAY', 'KXED_ENV'])

const PRODUCTION_ENV_VALUES = new Set(['production', 'prod', 'staging', 'stage', 'live', 'release'])

export interface NativeHostSafetyConfig {
  /** Tauri 构建/宿主配置对象或原文（JSON/TOML）。 */
  tauriConfig?: Record<string, unknown> | string
  /** Capacitor 构建/宿主配置对象或原文（JSON/TS）。 */
  capacitorConfig?: Record<string, unknown> | string
  /** 通用宿主配置对象或原文（JSON/TOML/TS）。 */
  hostConfig?: Record<string, unknown> | string
  /** 原生壳产物中的相对文件路径列表。 */
  bundleFiles?: readonly string[]
  /** 可选产物源码片段（校验 release 原生壳不包含 SW 注册逻辑）。 */
  bundleCodeSnippets?: readonly string[]
}

export interface PreflightInput {
  command: 'serve' | 'build'
  isSsr: boolean
  base: string
  serverHost: string | boolean | undefined
  options: ResolvedOptions
  env: Record<string, string | undefined>
  platform: NodeJS.Platform
  release?: boolean
  native?: NativeHostSafetyConfig
}

export interface PreflightResult {
  skip: boolean
  warnings: string[]
  errors: string[]
}

export function isProductionEnv(value: string | undefined): boolean {
  if (!value) return false
  return PRODUCTION_ENV_VALUES.has(value.trim().toLowerCase())
}

export function isLoopbackHost(host: string | boolean | undefined): boolean {
  if (host === undefined || host === false) return true
  if (host === true) return false
  const normalized = host
    .trim()
    .toLowerCase()
    .replace(/^\[|\]$/g, '')
  if (normalized === '' || normalized === 'localhost' || normalized === '::1') return true
  if (/^127\.(?:25[0-5]|2[0-4]\d|1?\d?\d)\.(?:25[0-5]|2[0-4]\d|1?\d?\d)\.(?:25[0-5]|2[0-4]\d|1?\d?\d)$/.test(normalized)) {
    return true
  }
  return false
}

export function isLoopbackBind(bind: string): boolean {
  const trimmed = bind.trim()
  if (!trimmed) return false
  if (trimmed.startsWith('[')) {
    const closeIndex = trimmed.indexOf(']')
    if (closeIndex === -1) return false
    return isLoopbackHost(trimmed.slice(1, closeIndex))
  }
  const lastColon = trimmed.lastIndexOf(':')
  const host = lastColon === -1 ? trimmed : trimmed.slice(0, lastColon)
  return isLoopbackHost(host)
}

export function isSameOriginBase(base: string): boolean {
  if (!base.startsWith('/') || base.startsWith('//')) return false
  if (base.includes('?') || base.includes('#')) return false
  return true
}

function isNonEmptyValue(value: unknown): boolean {
  if (value === null || value === undefined) return false
  if (typeof value === 'string') return value.trim().length > 0
  return true
}

function scanObjectForDevLeaks(label: string, obj: unknown, trail: string[], errors: string[]): void {
  if (obj === null || typeof obj !== 'object') return
  if (Array.isArray(obj)) {
    obj.forEach((item, index) => scanObjectForDevLeaks(label, item, [...trail, String(index)], errors))
    return
  }
  for (const [key, val] of Object.entries(obj as Record<string, unknown>)) {
    const nextTrail = [...trail, key]
    const dotted = nextTrail.join('.')
    if (key === 'devUrl' && isNonEmptyValue(val)) {
      errors.push(`[kxed] release 配置 (${label}) 禁止包含开发期字段 "${dotted}"`)
    } else if (key === 'dev_origin' && isNonEmptyValue(val)) {
      errors.push(`[kxed] release 配置 (${label}) 禁止包含开发期字段 "${dotted}"`)
    } else if (key === 'url' && trail[trail.length - 1] === 'server' && isNonEmptyValue(val)) {
      errors.push(`[kxed] release 配置 (${label}) 禁止包含开发期字段 "${dotted}"`)
    } else if (key === 'cleartext' && val === true) {
      errors.push(`[kxed] release 配置 (${label}) 禁止设置 "${dotted}: true"`)
    } else if (key === 'csp' && val === null) {
      errors.push(`[kxed] release 配置 (${label}) 禁止设置 "${dotted}: null"`)
    }
    scanObjectForDevLeaks(label, val, nextTrail, errors)
  }
}

function stripComments(text: string): string {
  return text
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .split('\n')
    .map((line) => line.replace(/(^|\s)(?:\/\/|#).*$/, '$1'))
    .join('\n')
}

function hasNestedServerUrl(cleaned: string): boolean {
  const serverRe = /\bserver\s*:\s*\{/g
  for (const match of cleaned.matchAll(serverRe)) {
    let depth = 1
    let idx = (match.index ?? 0) + match[0].length
    const start = idx
    while (idx < cleaned.length && depth > 0) {
      const ch = cleaned[idx]
      if (ch === '{') depth += 1
      else if (ch === '}') depth -= 1
      idx += 1
    }
    const block = cleaned.slice(start, idx)
    if (/\burl\s*:\s*(?!null\b|undefined\b|''|"")[^\s,}\]]+/i.test(block)) return true
  }
  return /\bserver\.url\s*[:=]\s*(?!null\b|undefined\b|''|"")[^\s,}\]]+/i.test(cleaned) || /\[server\][\s\S]*?\burl\s*=\s*(?!""|'')[^\s#]+/i.test(cleaned)
}

export function validateReleaseHostConfig(label: string, config: Record<string, unknown> | string, errors: string[]): void {
  if (typeof config !== 'string') {
    scanObjectForDevLeaks(label, config, [], errors)
    return
  }
  const trimmed = config.trim()
  if (trimmed.startsWith('{') || trimmed.startsWith('[')) {
    try {
      const parsed = JSON.parse(trimmed) as unknown
      scanObjectForDevLeaks(label, parsed, [], errors)
      return
    } catch {
      // 回退到文本扫描（例如带注释 JSONC 或非标准 JSON）
    }
  }
  const cleaned = stripComments(config)
  if (/\bdevUrl\s*[:=]\s*(?!null\b|undefined\b|''|"")[^\s,}\]]+/i.test(cleaned)) {
    errors.push(`[kxed] release 配置 (${label}) 禁止包含开发期字段 "devUrl"`)
  }
  if (hasNestedServerUrl(cleaned)) {
    errors.push(`[kxed] release 配置 (${label}) 禁止包含开发期字段 "server.url"`)
  }
  if (/\bcleartext\s*[:=]\s*true\b/i.test(cleaned)) {
    errors.push(`[kxed] release 配置 (${label}) 禁止设置 "cleartext: true"`)
  }
  if (/\bdev_origin\s*[:=]\s*(?!null\b|undefined\b|''|"")[^\s,}\]]+/i.test(cleaned)) {
    errors.push(`[kxed] release 配置 (${label}) 禁止包含开发期字段 "dev_origin"`)
  }
  if (/["']?csp["']?\s*[:=]\s*null\b/i.test(cleaned)) {
    errors.push(`[kxed] release 配置 (${label}) 禁止设置 "csp: null"`)
  }
}

export function validateNativeBundleArtifacts(target: TypesTarget, bundleFiles: readonly string[] | undefined, bundleCodeSnippets: readonly string[] | undefined, errors: string[]): void {
  if (!isNativeTarget(target)) return
  for (const file of bundleFiles ?? []) {
    const normalized = file.replace(/\\/g, '/').replace(/^\.\//, '')
    if (normalized === 'sw.js' || normalized.endsWith('/sw.js')) {
      errors.push(`[kxed] 原生壳产物（target=${target}）禁止包含 sw.js：${normalized}`)
    }
  }
  for (const snippet of bundleCodeSnippets ?? []) {
    if (/serviceWorker\s*\??\.\s*register\s*\(/.test(snippet)) {
      errors.push(`[kxed] 原生壳产物（target=${target}）禁止包含 Service Worker 注册逻辑 (serviceWorker.register)`)
      break
    }
  }
}

export function validateConfig(input: PreflightInput): PreflightResult {
  const warnings: string[] = []
  const errors: string[] = []
  const { options, command, base, serverHost, env, platform } = input

  if (!isSameOriginBase(base)) {
    errors.push(`[kxed] base ("${base}") 必须是同源绝对路径（例如 "/" 或 "/admin/"），不支持相对路径或带协议头的地址`)
  }

  if (options.types.source === 'http' && !options.types.token?.env) {
    errors.push('[kxed] types.source 为 "http" 时必须配置 types.token: { env: "..." }')
  }

  if (options.ssr.enabled || input.isSsr) {
    if (!options.ssr.fileName.trim()) {
      errors.push('[kxed] ssr.fileName 不能为空')
    }
    if (!options.ssr.outDir.trim()) {
      errors.push('[kxed] ssr.outDir 不能为空')
    }
  }

  if (command === 'serve' && options.backend.mode === 'spawn') {
    if (platform === 'win32') {
      errors.push('[kxed] backend.mode "spawn" 仅支持 POSIX，Windows 请改用 backend.mode: "attach"')
    }
    const envName = env.KXED_ENV ?? options.backend.env.KXED_ENV
    if (isProductionEnv(envName)) {
      errors.push(`[kxed] 检测到生产类 KXED_ENV="${envName}"，拒绝以 spawn 模式启动后端`)
    }
    const customBind = options.backend.env.KXED__SERVER__HTTP__BIND
    if (customBind !== undefined && !isLoopbackBind(customBind)) {
      errors.push(`[kxed] backend.env.KXED__SERVER__HTTP__BIND="${customBind}" 不是回环地址，拒绝启动`)
    }
    if (!isLoopbackHost(serverHost)) {
      if (!options.dev.allowLan) {
        errors.push(`[kxed] server.host="${String(serverHost)}" 不是回环地址，默认拒绝启动；若确需局域网访问请显式设置 dev.allowLan: true`)
      } else {
        warnings.push(`[kxed] 警告：已启用 dev.allowLan 且 server.host="${String(serverHost)}"，开发服务与代理接口暴露在非回环网络上`)
      }
    }
  }

  if (command === 'build' || input.release) {
    if (options.pwa.enabled && isNativeTarget(options.types.target)) {
      warnings.push(`[kxed] target="${options.types.target}" 下已自动禁用 PWA Service Worker 注册`)
    }
    if (input.native?.tauriConfig !== undefined) {
      validateReleaseHostConfig('tauriConfig', input.native.tauriConfig, errors)
    }
    if (input.native?.capacitorConfig !== undefined) {
      validateReleaseHostConfig('capacitorConfig', input.native.capacitorConfig, errors)
    }
    if (input.native?.hostConfig !== undefined) {
      validateReleaseHostConfig('hostConfig', input.native.hostConfig, errors)
    }
    validateNativeBundleArtifacts(options.types.target, input.native?.bundleFiles, input.native?.bundleCodeSnippets, errors)
  }

  return { skip: false, warnings, errors }
}

export async function validateReleaseArtifactsOnDisk(params: { target: TypesTarget; webDir: string; configPaths: readonly string[]; rootDir: string }): Promise<string[]> {
  const errors: string[] = []
  const candidateConfigs = [...params.configPaths]
  if (candidateConfigs.length === 0) {
    const defaults = params.target === 'tauri' || params.target === 'desktop' ? ['tauri.conf.json', 'src-tauri/tauri.conf.json'] : params.target === 'capacitor' ? ['capacitor.config.json', 'capacitor.config.ts'] : []
    for (const rel of defaults) {
      candidateConfigs.push(path.resolve(params.rootDir, rel))
    }
  }

  for (const cfgPath of candidateConfigs) {
    try {
      const content = await fs.readFile(cfgPath, 'utf8')
      validateReleaseHostConfig(path.basename(cfgPath), content, errors)
    } catch {
      // 文件不存在时跳过自动探测
    }
  }

  if (isNativeTarget(params.target)) {
    const bundleFiles: string[] = []
    const snippets: string[] = []
    async function walk(dir: string, prefix: string): Promise<void> {
      let entries: import('node:fs').Dirent[]
      try {
        entries = await fs.readdir(dir, { withFileTypes: true })
      } catch {
        return
      }
      for (const entry of entries) {
        const full = path.join(dir, entry.name)
        const rel = prefix ? `${prefix}/${entry.name}` : entry.name
        if (entry.isDirectory()) {
          await walk(full, rel)
        } else if (entry.isFile()) {
          bundleFiles.push(rel)
          if (/\.(?:html|js|mjs|cjs)$/.test(entry.name)) {
            const text = await fs.readFile(full, 'utf8').catch(() => '')
            if (text.includes('serviceWorker')) snippets.push(text)
          }
        }
      }
    }
    await walk(params.webDir, '')
    validateNativeBundleArtifacts(params.target, bundleFiles, snippets, errors)
  }

  return errors
}

export interface BuildBackendEnvInput {
  baseEnv: Record<string, string | undefined>
  backendEnv: Record<string, string>
  port: number
  addrFile: string
}

export function buildBackendEnv(input: BuildBackendEnvInput): Record<string, string> {
  const result: Record<string, string> = {}
  for (const [key, value] of Object.entries(input.baseEnv)) {
    if (value !== undefined) result[key] = value
  }

  for (const [key, value] of Object.entries(input.backendEnv)) {
    if (INJECTED_ENV_KEYS.has(key)) continue
    if (key.startsWith('KXED_') && input.baseEnv[key] !== undefined) continue
    result[key] = value
  }

  // 四项白名单环境变量不覆盖用户 shell 已设值。
  const injected: Record<string, string> = {
    KXED__SERVER__HTTP__BIND: `127.0.0.1:${input.port}`,
    KXED__SERVER__ADDR_FILE: input.addrFile,
    KXED__SERVER__SHUTDOWN__DRAIN_DELAY: '0s',
    KXED_ENV: 'development',
  }
  for (const [key, value] of Object.entries(injected)) {
    if (input.baseEnv[key] === undefined) {
      result[key] = value
    }
  }

  return result
}
