export * from './updater-types.js'

export type ProcedureKind = 'query' | 'mutation' | 'subscription'

export interface ProcedureInfo {
  kind: ProcedureKind
  stream: boolean
  idempotent?: boolean
}

export interface CallOptions {
  signal?: AbortSignal
  headers?: Record<string, string>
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

export interface Transport {
  call(name: string, input: unknown, options: CallOptions): Promise<unknown>
  stream(name: string, input: unknown, options: CallOptions): Promise<FrameStream>
}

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
  return error instanceof RpcError && (code === undefined || error.code === code)
}

export const DISCONNECTED = 'rpc_disconnected'

export function disconnected(reason: unknown): RpcError {
  return new RpcError(0, {
    error: DISCONNECTED,
    message: reason instanceof Error ? reason.message : String(reason),
  })
}

export function offlineError(message = 'network is offline'): RpcError {
  return new RpcError(503, {
    status: 503,
    error: 'unavailable',
    code: 'unavailable',
    message,
    details: { reason: 'offline' },
    failure: { class: 'not_executed', executed: false },
  })
}

export function cancelledError(message = 'rpc call cancelled'): RpcError {
  return new RpcError(499, {
    status: 499,
    error: 'rpc_cancelled',
    code: 'rpc_cancelled',
    message,
  })
}

export interface PluginListenerHandle {
  remove(): Promise<void>
}

export interface CapacitorGlobal {
  isNativePlatform?: () => boolean
  getPlatform?: () => string
  Plugins?: Record<string, unknown>
  registerPlugin?: <T>(pluginName: string, implementations?: Record<string, unknown>) => T
}

export interface KxedRpcConfigureRequest {
  baseUrl: string
  wsUrl?: string
  loginContracts?: string[]
  logoutContracts?: string[]
  apiVersion?: number
  keychainService?: string
}

export interface KxedRpcCallRequest {
  name: string
  input: unknown
  callId: string
  transportMode?: 'http' | 'ws' | 'auto'
  idempotencyKey?: string | null
  confirmation?: string | null
  apiVersion?: number | null
  headers?: Record<string, string>
}

export interface KxedRpcCallResponse {
  result: unknown
  status: number
  apiVersion?: number
}

export interface KxedRpcStreamStartRequest extends KxedRpcCallRequest {
  lastEventId?: string | null
}

export interface KxedRpcStreamStartResponse {
  callId: string
  kind?: ProcedureKind
  single?: { value: unknown }
}

export interface KxedRpcStreamFrameEvent {
  callId: string
  frame: Frame
}

export interface KxedRpcStatusResponse {
  online: boolean
  hasToken: boolean
  keychainAvailable: boolean
}

export interface KxedRpcPlugin {
  configure(options: KxedRpcConfigureRequest): Promise<void>
  call(options: KxedRpcCallRequest): Promise<KxedRpcCallResponse>
  startStream(options: KxedRpcStreamStartRequest): Promise<KxedRpcStreamStartResponse>
  cancelStream(options: { callId: string }): Promise<void>
  ackStream(options: { callId: string; n: number }): Promise<void>
  getStatus(): Promise<KxedRpcStatusResponse>
  clearCredentials(): Promise<void>
  addListener(
    eventName: 'kxedRpcFrame',
    listenerFunc: (event: KxedRpcStreamFrameEvent) => void,
  ): Promise<PluginListenerHandle>
}

export interface SubWebViewOpenOptions {
  appId: string
  packDir?: string
  entry?: string
  permissions: string[]
  connectSrc?: string[]
  scopedToken?: string
  safeAreaInsets?: { top: number; right: number; bottom: number; left: number }
  volume?: number
  title?: string
  /** Per-call deadline of the injected `$kxedSubApp.call`; defaults to 30 s. Raise it for capabilities that wait on the user. */
  callTimeoutMs?: number
}

export interface SubWebViewRpcEvent {
  appId: string
  requestId: string
  method: string
  params: unknown
  requiresConfirmation: boolean
}

export interface SubWebViewState {
  open: boolean
  appId?: string
  permissions: string[]
}

export interface KxedSubWebViewPlugin {
  open(options: SubWebViewOpenOptions): Promise<{ opened: boolean; appId: string }>
  close(options: { appId: string }): Promise<{ closed: boolean; memoryReleased: boolean }>
  resolveRpc(options: {
    appId: string
    requestId: string
    ok: boolean
    result?: unknown
    error?: ErrorBody
  }): Promise<void>
  getState(options: { appId: string }): Promise<SubWebViewState>
  addListener(
    eventName: 'subRpcRequest' | 'subWebViewClosed',
    listenerFunc: (event: Record<string, unknown>) => void,
  ): Promise<PluginListenerHandle>
}

export type LocalExecutor = (name: string, input: unknown, options: CallOptions) => Promise<unknown>

export interface WasmWorkerLike {
  postMessage(message: unknown, transfer?: Transferable[]): void
  terminate(): void
  addEventListener(type: 'message' | 'error', listener: (event: { data?: unknown; message?: string }) => void): void
  removeEventListener(type: 'message' | 'error', listener: (event: { data?: unknown; message?: string }) => void): void
}

export interface UniffiLocalBridge {
  /** In-process C-ABI / UniFFI only; loopback HTTP listening on mobile is forbidden. */
  readonly mode: 'in_process_uniffi'
  call(name: string, inputJson: string, metaJson: string): Promise<string>
  dispose?(): Promise<void>
}

export interface DescribeResponse {
  api_version: number
  procedures: Array<{ name: string; kind?: ProcedureKind }>
}

export interface HybridTransportOptions {
  remote?: Transport
  localPrefixes?: string[]
  localExecutors?: Record<string, LocalExecutor>
  wasmWorker?: WasmWorkerLike
  uniffiBridge?: UniffiLocalBridge
  uniffiBindUrl?: string
  apiVersion?: number
  onUpgradeRequired?: (error: RpcError) => void | Promise<void>
}
