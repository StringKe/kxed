import type { CommandKind, WireCall, WireMessage, WireUpdate } from './wire'

// 传输模式：get 是能力协商，query 是只读批，post 与 websocket 是写入批。
export type RequestMode = 'get' | 'query' | 'post' | 'websocket'

// 写入批走哪条通道。auto 让 transport manager 按当前能力与连接状态挑。
export type MutationPolicy = 'auto' | 'post' | 'websocket'

// 服务端协商出的单次请求预算，超出的批在发出前就被本地拒绝。
export interface KxedLimits {
  operations: number
  request_bytes: number
  store_bytes: number
  command_timeout_ms?: number
  upload_idle_timeout_ms?: number
  upload_response_timeout_ms?: number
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
  // 结果经 `$field.append` 接到字段已有列表之后，而不是整体替换；目标必须是 `field:` 路径。
  append?: boolean
  // 字节直接 PUT 到服务端签发的对象存储 URL，不经过 Livecell 上传端点；字段由 `FileUpload::direct()` 声明。
  direct?: boolean
  // 自定义服务端 Multipart 上传端点；由 `FileUpload::upload_url()` 声明。
  uploadUrl?: string
  // 自定义直传签名 URL 获取端点；由 `FileUpload::presign_url()` 声明。
  presignUrl?: string
  signal?: AbortSignal
}

export type KxedUploadOnlyOptions = Omit<KxedUploadOptions, 'multiple' | 'append'>

// 一次上传成功后服务端回执的文件描述，token 是后续引用该文件的唯一句柄。
export interface KxedUploadedFile {
  token: string
  name: string
  content_type: string
  size: number
}

// 一次动作在服务端应用后的结果：value 是本次目标的返回，returns 是整批的返回序列。
export interface KxedResult {
  value: unknown
  returns: unknown[]
  revision: number
}

// 请求面合同。参数与返回都是协议数据形状，因此定义在协议层，client/requests.ts 是它的实现，dom 与 extensions 只按这个面调用。
export interface KxedRequestBrowser {
  get(): Promise<KxedCapabilities>
  query(request: KxedQueryRequest): Promise<KxedResult>
  post(request: KxedMutationRequest): Promise<KxedResult>
  websocket(request: KxedMutationRequest): Promise<KxedResult>
  call(method: string, params?: readonly unknown[], options?: KxedCallOptions): Promise<KxedResult>
  update(path: string, value: unknown, options?: KxedMutationOptions): Promise<KxedResult>
  batch(request: KxedMutationRequest, options?: KxedMutationOptions): Promise<KxedResult>
  upload(field: string, files: FileList | readonly File[], options?: KxedUploadOptions): Promise<KxedResult>
  // 把文件传到上传端点并返回签发结果，不向任何字段写值；field 只用来挑登记的上传目标。
  // 逐个上传，第一个失败就 reject；已成功的文件没有归还接口，调用方一次只传一个文件。
  uploadOnly(field: string, files: FileList | readonly File[], options?: KxedUploadOnlyOptions): Promise<KxedUploadedFile[]>
  // 请服务端把一张外部图片下载并存下来，返回形状与上传相同；不向任何字段写值。
  importImage(field: string, url: string, options?: { signal?: AbortSignal }): Promise<KxedUploadedFile>
}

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

// 随命令走的乐观操作句柄：回执 morph 应用之前通知它「服务端结论已到」。
export interface CommandTag {
  respond(): void
}

export interface Command {
  scope: string
  target: string
  payload: Record<string, unknown>
  kind: CommandKind
  loading: HTMLElement | null
  modalPath?: string
  replace: boolean
  operation: 'none' | 'update' | 'call' | 'batch'
  dispatch?: DispatchRequest
  preferredTransport?: MutationPolicy | 'query'
  waiters?: KxedWaiter[]
  optimistic?: CommandTag[]
  // 重发一条结果未知的命令：沿用原 event_id，服务端已完成的结果按 event_id 回放。
  resendEventId?: string
  // 同一次动作被上限拆开后的后一条：本条成功才入队，失败则整串作废；等待方在最后一条结算。
  next?: Command
}

export interface ActiveCommand extends Command {
  eventId: string
  outgoing: WireMessage
  timer: number
  replayCount: number
  transport: 'websocket' | 'http' | 'query'
  sentAt: number
  acked?: boolean
  superseded?: boolean
  received?: boolean
  busyRetries: number
}
