import type { CommandKind, KxedResult, MutationPolicy } from '../api'
import type { WireCall, WireMessage, WireUpdate } from './wire'

export interface KxedWaiter {
  resolve(result: KxedResult): void
  reject(error: unknown): void
}

export interface QueryDispatchRequest {
  kind: 'query'
  transport: 'query'
  updates: []
  calls: WireCall[]
}

export interface MutationDispatchRequest {
  kind: 'event'
  transport: MutationPolicy
  updates: WireUpdate[]
  calls: WireCall[]
}

// remount 只走 HTTP POST（需要 Set-Cookie），target 承载要重挂的完整 URL，updates 只允许 field: 前缀。
export interface RemountDispatchRequest {
  kind: 'remount'
  transport: 'post'
  updates: WireUpdate[]
  calls: []
}

export type DispatchRequest = QueryDispatchRequest | MutationDispatchRequest | RemountDispatchRequest

export interface Command {
  scope: string
  target: string
  payload: Record<string, unknown>
  kind: CommandKind
  loading: HTMLElement | null
  replace: boolean
  operation: 'none' | 'update' | 'call' | 'batch'
  dispatch?: DispatchRequest
  preferredTransport?: MutationPolicy | 'query'
  waiters?: KxedWaiter[]
}

export interface ActiveCommand extends Command {
  eventId: string
  outgoing: WireMessage
  timer: number
  replayCount: number
  transport: 'websocket' | 'http' | 'query'
  superseded?: boolean
}
