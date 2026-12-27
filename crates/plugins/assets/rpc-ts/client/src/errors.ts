// 所有传输共用的错误载荷与客户端错误类型，与服务端 `ErrorBody` 同形；`./app rpc ts` 把它与 runtime.ts 一起写进生成物。

export interface Violation {
  field: string
  rule: string
  params: Record<string, string>
  message: string
}

export type FailureClass = 'not_executed' | 'indeterminate' | 'settled'

export interface ErrorBody {
  status?: number
  error?: string
  code?: string
  message?: string
  fields?: Record<string, string[]>
  violations?: Violation[]
  details?: Record<string, string>
  retry_after?: number
  failure?: { class: FailureClass; executed: boolean }
}

export class RpcError extends Error {
  readonly status: number
  readonly code: string
  readonly fields: Record<string, string[]>
  readonly violations: Violation[]
  readonly details: Record<string, string>
  readonly retryAfter?: number
  readonly failure?: { class: FailureClass; executed: boolean }
  readonly cause?: unknown

  constructor(status: number, body: ErrorBody | null | undefined, cause?: unknown) {
    super(body?.message ?? `rpc failed with ${status}`)
    this.name = 'RpcError'
    this.status = body?.status ?? status
    this.code = body?.error ?? body?.code ?? 'rpc_failed'
    this.fields = body?.fields ?? {}
    this.violations = body?.violations ?? []
    this.details = body?.details ?? {}
    this.retryAfter = body?.retry_after
    this.failure = body?.failure
    if (cause !== undefined) this.cause = cause
  }
}

/** 不带 code 时判断是不是 RpcError，带 code 时再比对错误码。 */
export function isRpcError(error: unknown, code?: string): error is RpcError {
  return error instanceof RpcError && (code === undefined || error.code === code)
}
