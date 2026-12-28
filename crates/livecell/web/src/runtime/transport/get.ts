import type { KxedCapabilities, KxedLimits, RequestMode } from '#runtime/protocol/index'
import type { HttpChannel } from './http'

const MODES = new Set<RequestMode>(['get', 'query', 'post', 'websocket'])
// 与命令 deadline 同档：重挂先等这次 GET，被 SIGSTOP 的节点握手后永不应答时不能无限期挂住恢复路径。
const CAPABILITIES_TIMEOUT_MS = 8000

export class GetTransport {
  readonly #channel: HttpChannel
  #cached: Promise<KxedCapabilities> | null = null

  constructor(channel: HttpChannel) {
    this.#channel = channel
  }

  async #load(): Promise<KxedCapabilities> {
    const controller = new AbortController()
    const deadline = window.setTimeout(() => controller.abort(), CAPABILITIES_TIMEOUT_MS)
    let value: unknown
    try {
      value = await this.#channel.get(controller.signal)
    } finally {
      window.clearTimeout(deadline)
    }
    if (!value || typeof value !== 'object') throw new Error('Invalid Livecell capabilities')
    const capability = value as { protocol?: unknown; transport?: unknown; limits?: unknown }
    if (!Number.isSafeInteger(capability.protocol) || !Array.isArray(capability.transport) || !capability.transport.every((mode) => typeof mode === 'string' && MODES.has(mode as RequestMode))) throw new Error('Invalid Livecell capabilities')
    const result: KxedCapabilities = { protocol: capability.protocol as number, transport: [...new Set(capability.transport as RequestMode[])] }
    if (capability.limits !== undefined) result.limits = decodeLimits(capability.limits)
    return result
  }

  capabilities(refresh = false) {
    if (refresh) this.#cached = null
    this.#cached ??= this.#load()
    return this.#cached.catch((error) => {
      this.#cached = null
      throw error
    })
  }
}

// limits 是 remount 表单态截断的运行时依据：按服务端真实配置截断，而不是硬编码常量。
function decodeLimits(value: unknown): KxedLimits {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Invalid Livecell capabilities')
  const limits = value as Record<string, unknown>
  const operations = limits.operations
  const requestBytes = limits.request_bytes
  const storeBytes = limits.store_bytes
  if (!safePositive(operations) || !safePositive(requestBytes) || !safePositive(storeBytes)) throw new Error('Invalid Livecell capabilities')
  const result: KxedLimits = { operations: operations as number, request_bytes: requestBytes as number, store_bytes: storeBytes as number }
  // command_timeout_ms 为可选字段：缺失或不合法时按固定节拍判超时，不让整个能力体失效。
  if (safePositive(limits.command_timeout_ms)) result.command_timeout_ms = limits.command_timeout_ms
  if (safePositive(limits.upload_idle_timeout_ms)) result.upload_idle_timeout_ms = limits.upload_idle_timeout_ms
  if (safePositive(limits.upload_response_timeout_ms)) result.upload_response_timeout_ms = limits.upload_response_timeout_ms
  return result
}

function safePositive(value: unknown): value is number {
  return Number.isSafeInteger(value) && (value as number) > 0
}
