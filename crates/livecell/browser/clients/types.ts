export type ClientState = 'idle' | 'connecting' | 'open' | 'reconnecting' | 'closed'

export type Unsubscribe = () => void

export type HeaderMap = Record<string, string>

export type HeadersProvider = HeaderMap | (() => HeaderMap | Promise<HeaderMap>)

export interface RetryPolicy {
  maxAttempts?: number
  baseDelayMs?: number
  maxDelayMs?: number
  jitter?: () => number
  shouldRetry?: (error: unknown, attempt: number) => boolean
}

export interface SseEvent {
  event: string
  data: string
  id?: string
  retry?: number
}

export interface BaseClient {
  readonly protocol: string
  readonly url: string
  state(): ClientState
  onState(listener: (state: ClientState) => void): Unsubscribe
  close(reason?: unknown): void | Promise<void>
}

export interface CommandRequestOptions {
  method?: string
  headers?: HeaderMap
  signal?: AbortSignal
  timeoutMs?: number
  credentials?: RequestCredentials
}

export interface CommandTransportClient extends BaseClient {
  send<TReq = unknown, TRes = unknown>(payload: TReq, options?: CommandRequestOptions): Promise<TRes>
}

export interface PushStreamClient<TMessage = unknown> extends BaseClient {
  connect(): void | Promise<void>
  onMessage(listener: (message: TMessage) => void): Unsubscribe
  onError?(listener: (error: unknown) => void): Unsubscribe
  rebind?(headers: HeaderMap): void | Promise<void>
}

export interface BidirectionalClient<TOut = unknown, TIn = unknown> extends PushStreamClient<TIn> {
  send(payload: TOut): boolean | Promise<boolean | void>
}

export interface DatagramClient extends BaseClient {
  sendDatagram(bytes: Uint8Array): Promise<void>
  onDatagram(listener: (bytes: Uint8Array) => void): Unsubscribe
}

export interface PooledClientHandle<T extends BaseClient = BaseClient> {
  readonly key: string
  readonly client: T
  readonly pooled: boolean
  release(): void
}

export function isPooledHandle<T extends BaseClient>(value: T | PooledClientHandle<T> | undefined | null): value is PooledClientHandle<T> {
  return Boolean(value && typeof value === 'object' && 'client' in value && typeof (value as PooledClientHandle<T>).release === 'function')
}

export function computeBackoffDelay(attempt: number, policy?: RetryPolicy, minDelayMs = 0): number {
  const base = policy?.baseDelayMs ?? 250
  const max = policy?.maxDelayMs ?? 30000
  const jitter = policy?.jitter ?? Math.random
  const raw = Math.min(max, base * 2 ** Math.max(0, attempt))
  const delayed = Math.round(raw * jitter())
  return Math.max(minDelayMs, delayed)
}

export async function resolveHeaders(provider?: HeadersProvider): Promise<HeaderMap> {
  if (!provider) return {}
  if (typeof provider === 'function') return { ...(await provider()) }
  return { ...provider }
}

export function parseRetryAfterMs(value: string | null): number {
  if (!value || value.trim() === '') return 0
  const seconds = Number(value)
  if (Number.isFinite(seconds)) return Math.max(0, Math.round(seconds * 1000))
  const ts = Date.parse(value)
  return Number.isNaN(ts) ? 0 : Math.max(0, ts - Date.now())
}
