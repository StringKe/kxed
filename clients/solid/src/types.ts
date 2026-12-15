/** 与 `rpc-ts` 运行时及 `WebSsrPlugin` 契约对齐的共享类型定义。 */

export type ProcedureKind = 'query' | 'mutation' | 'subscription'

export interface AbortSignalLike {
  readonly aborted: boolean
  readonly reason?: unknown
  addEventListener?(type: 'abort', listener: () => void, options?: { once?: boolean }): void
  removeEventListener?(type: 'abort', listener: () => void): void
}

export interface CallOptions {
  signal?: AbortSignal
  headers?: Record<string, string>
  serializedInput?: string
}

export interface RpcViolation {
  field: string
  rule: string
  params: Record<string, string>
  message: string
}

export type RpcFailureClass = 'not_executed' | 'indeterminate' | 'settled'

export interface ErrorBody {
  status?: number
  error?: string
  code?: string
  message?: string
  fields?: Record<string, string[]>
  violations?: RpcViolation[]
  details?: Record<string, string>
  retry_after?: number
  failure?: { class: RpcFailureClass; executed: boolean }
}

export class RpcError extends Error {
  readonly status: number
  readonly code: string
  readonly fields: Record<string, string[]>
  readonly violations: RpcViolation[]
  readonly details: Record<string, string>
  readonly retryAfter?: number
  readonly failure?: { class: RpcFailureClass; executed: boolean }

  constructor(status: number, body: ErrorBody | null | undefined) {
    super(body?.message ?? `rpc failed with ${status}`)
    this.name = 'RpcError'
    this.status = body?.status ?? status
    this.code = body?.error ?? body?.code ?? 'rpc_failed'
    this.fields = body?.fields ?? {}
    this.violations = body?.violations ?? []
    this.details = body?.details ?? {}
    this.retryAfter = body?.retry_after
    this.failure = body?.failure
  }
}

export function isRpcError(error: unknown, code?: string): error is RpcError {
  if (!error || typeof error !== 'object') return false
  if (error instanceof RpcError) {
    return code === undefined || error.code === code
  }
  const record = error as { name?: unknown; code?: unknown; status?: unknown }
  if (record.name !== 'RpcError' && typeof record.status !== 'number') return false
  return code === undefined || record.code === code
}

export function getRpcErrorStatus(error: unknown): number | undefined {
  if (!error || typeof error !== 'object') return undefined
  const record = error as { status?: unknown }
  return typeof record.status === 'number' ? record.status : undefined
}

export function getRpcErrorCode(error: unknown): string | undefined {
  if (!error || typeof error !== 'object') return undefined
  const record = error as { code?: unknown; error?: unknown }
  if (typeof record.code === 'string') return record.code
  if (typeof record.error === 'string') return record.error
  return undefined
}

export type Frame =
  | { kind: 'item'; payload: unknown; seq?: number }
  | { kind: 'error'; payload: ErrorBody }
  | { kind: 'done' }

export interface FrameStream {
  kind?: ProcedureKind
  single?: { value: unknown }
  frames: AsyncIterator<Frame>
}

/** 与 `crates/plugins/assets/rpc-ts/client/src/runtime.ts` 等价的统一传输契约。 */
export interface Transport {
  call(name: string, input: unknown, options: CallOptions): Promise<unknown>
  stream(name: string, input: unknown, options: CallOptions): Promise<FrameStream>
}

export interface KxedSsrSetCookie {
  name: string
  value: string
  path?: string
  domain?: string
  maxAge?: number
  httpOnly?: boolean
  secure?: boolean
  sameSite?: 'Strict' | 'Lax' | 'None'
}

export interface KxedSsrContext {
  locale: string
  fallbackLocale: string
  tenant?: string
  viewer: {
    authenticated: boolean
    id?: string
    roles: string[]
  }
  flags: Record<string, boolean>
  traceId: string
  buildId: string
  apiVersion: number
  serverOnly: {
    csrfToken?: string
    cspNonce?: string
  }
  plugins: Record<string, unknown>
}

export interface KxedSsrRequest {
  url: string
  method: string
  headers: Record<string, string>
  cookies: Record<string, string>
  context: KxedSsrContext
}

export interface KxedSsrResult {
  html: string
  head?: string
  htmlAttrs?: Record<string, string>
  status?: number
  redirect?: string
  headers?: Record<string, string>
  setCookies?: KxedSsrSetCookie[]
  dehydrated?: Record<string, unknown>
}
