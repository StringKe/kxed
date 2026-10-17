import type { WireCommandError } from '../protocol/response'

export class KxedCommandError extends Error {
  readonly code: string
  readonly operationIndex: number
  readonly target: string
  readonly field: string | undefined
  readonly returns: unknown[]
  readonly revision: number

  constructor(error: WireCommandError, returns: unknown[], revision: number) {
    super(error.message)
    this.name = 'KxedCommandError'
    this.code = error.code
    this.operationIndex = error.operation_index
    this.target = error.target
    this.field = error.field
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
