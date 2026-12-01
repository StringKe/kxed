import type { ResolvedOptions } from './options.ts'

// 插件仅允许注入这四项环境变量，绝不修改任何 security.* 配置。
export const INJECTED_ENV_KEYS = new Set(['KXED__SERVER__HTTP__BIND', 'KXED__SERVER__ADDR_FILE', 'KXED__SERVER__SHUTDOWN__DRAIN_DELAY', 'KXED_ENV'])

const PRODUCTION_ENV_VALUES = new Set(['production', 'prod', 'staging', 'stage', 'live', 'release'])

export interface PreflightInput {
  command: 'serve' | 'build'
  isSsr: boolean
  base: string
  serverHost: string | boolean | undefined
  options: ResolvedOptions
  env: Record<string, string | undefined>
  platform: NodeJS.Platform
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

export function validateConfig(input: PreflightInput): PreflightResult {
  if (input.isSsr) {
    return { skip: true, warnings: [], errors: [] }
  }

  const warnings: string[] = []
  const errors: string[] = []
  const { options, command, base, serverHost, env, platform } = input

  if (!isSameOriginBase(base)) {
    errors.push(`[kxed] base ("${base}") 必须是同源绝对路径（例如 "/" 或 "/admin/"），不支持相对路径或带协议头的地址`)
  }

  if (options.types.source === 'http' && !options.types.token?.env) {
    errors.push('[kxed] types.source 为 "http" 时必须配置 types.token: { env: "..." }')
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

  return { skip: false, warnings, errors }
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
