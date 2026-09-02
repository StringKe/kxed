export type RequestMode = 'get' | 'query' | 'post' | 'websocket'
export type MutationPolicy = 'auto' | 'post' | 'websocket'
export type CommandKind = 'connect' | 'event' | 'query' | 'navigate' | 'drop' | 'remount'

export interface KxedLimits {
  operations: number
  request_bytes: number
  store_bytes: number
}

export interface KxedRemountedDetail {
  restored: number
  truncated: string[]
}

export interface KxedRestoreTruncatedDetail {
  paths: string[]
}

export interface KxedOfflineDetail {
  attempts: number
}

export interface KxedBrowser {
  readonly request: KxedRequestBrowser
  send(target: string, payload?: Record<string, unknown>): Promise<KxedResult>
  navigate(url: string): Promise<KxedResult>
  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose
  hook(name: string, handler: KxedHookHandler, options?: KxedHookOptions): KxedDispose
  directive(name: string, events: string[], handler: KxedDirectiveHandler): KxedDispose
  use(plugin: KxedPlugin): KxedDispose
}

export interface KxedRequestBrowser {
  get(): Promise<KxedCapabilities>
  query(request: KxedQueryRequest): Promise<KxedResult>
  post(request: KxedMutationRequest): Promise<KxedResult>
  websocket(request: KxedMutationRequest): Promise<KxedResult>
  call(method: string, params?: readonly unknown[], options?: KxedCallOptions): Promise<KxedResult>
  update(path: string, value: unknown, options?: KxedMutationOptions): Promise<KxedResult>
  batch(request: KxedMutationRequest, options?: KxedMutationOptions): Promise<KxedResult>
  upload(field: string, files: FileList | readonly File[], options?: KxedUploadOptions): Promise<KxedResult>
}

export interface KxedCapabilities {
  protocol: number
  transport: RequestMode[]
  limits?: KxedLimits
}

export interface KxedCall {
  method: string
  params?: readonly unknown[]
  metadata?: Readonly<Record<string, unknown>>
}

export interface KxedUpdate {
  path: string
  value: unknown
}

export interface KxedQueryRequest {
  calls: readonly KxedCall[]
}

export interface KxedMutationRequest {
  updates?: readonly KxedUpdate[]
  calls?: readonly KxedCall[]
}

export interface KxedCallOptions {
  metadata?: Readonly<Record<string, unknown>>
  transport?: MutationPolicy
}

export interface KxedMutationOptions {
  transport?: MutationPolicy
}

export interface KxedUploadOptions {
  multiple?: boolean
  signal?: AbortSignal
}

export interface KxedUploadedFile {
  token: string
  name: string
  content_type: string
  size: number
}

export interface KxedPlugin {
  name: string
  setup(kxed: KxedBrowser): void | KxedDispose
}

export interface KxedResult {
  value: unknown
  returns: unknown[]
  revision: number
}

export interface KxedCommandError extends Error {
  code: string
  operationIndex: number
  target: string
  returns: unknown[]
  revision: number
}

export interface KxedHookOptions {
  priority?: number
}

export type KxedHookHandler = (detail: unknown) => void
export type KxedDirectiveHandler = (element: HTMLElement, event: Event, expression: string) => void
export type KxedDispose = () => void

export interface AlpineMorphOptions {
  key(element: Element): string | null
  lookahead?: boolean
}

export interface AlpineRuntime {
  morph(target: Element, html: string, options?: AlpineMorphOptions): void
  magic(name: string, factory: () => KxedBrowser): void
}

declare global {
  interface Window {
    $kxed: KxedBrowser
    Alpine: AlpineRuntime
  }
}
