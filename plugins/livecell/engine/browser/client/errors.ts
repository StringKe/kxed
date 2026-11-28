import type { WireMessage } from '../protocol'
import type { WireCommandError } from '../protocol/response'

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
