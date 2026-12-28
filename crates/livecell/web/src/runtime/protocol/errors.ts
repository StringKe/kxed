import type { WireMessage } from './index'
import type { WireCommandError } from './response'

export class KxedCommandError extends Error {
  readonly code: string
  readonly operationIndex: number
  readonly target: string
  readonly fields: Readonly<Record<string, readonly string[]>>
  readonly returns: unknown[]
  readonly revision: number

  constructor(error: WireCommandError, returns: unknown[], revision: number) {
    super(error.message)
    this.name = 'KxedCommandError'
    this.code = error.code
    this.operationIndex = error.operation_index
    this.target = error.target
    this.fields = error.fields ?? {}
    this.returns = returns
    this.revision = revision
  }
}

export class LivecellDisconnectedError extends Error {
  constructor() {
    super('Livecell WebSocket disconnected')
    this.name = 'LivecellDisconnectedError'
  }
}

// 重挂期间命令的结局：sent 为真是已发出、结果未确认的在途命令（服务端可能已执行），为假是根本没发出的排队命令。失败提示据此选文案，两者都不自动重放。
export class LivecellRemountError extends Error {
  readonly sent: boolean

  constructor(sent: boolean) {
    super('Livecell page is remounting')
    this.sent = sent
    this.name = 'LivecellRemountError'
  }
}

export function reportError(detail: unknown) {
  window.dispatchEvent(new CustomEvent('livecell:error', { detail }))
}

export function serializationError(message: WireMessage): Error | null {
  try {
    JSON.stringify(message)
    return null
  } catch (cause) {
    return new Error(`Livecell command payload is not JSON serializable: ${cause instanceof Error ? cause.message : String(cause)}`)
  }
}
