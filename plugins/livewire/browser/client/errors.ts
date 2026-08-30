import type { KxedCommandError as KxedCommandErrorContract } from '../api'

interface WireCommandError {
  code: string
  message: string
  operation_index: number
  target: string
}

export class KxedCommandError extends Error implements KxedCommandErrorContract {
  readonly code: string
  readonly operationIndex: number
  readonly target: string
  readonly returns: unknown[]
  readonly revision: number

  constructor(error: WireCommandError, returns: unknown[], revision: number) {
    super(error.message)
    this.name = 'KxedCommandError'
    this.code = error.code
    this.operationIndex = error.operation_index
    this.target = error.target
    this.returns = returns
    this.revision = revision
  }
}
