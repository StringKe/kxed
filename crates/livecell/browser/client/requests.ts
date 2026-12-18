import type { DispatchRequest, KxedCall, KxedCallOptions, KxedCapabilities, KxedMutationOptions, KxedMutationRequest, KxedQueryRequest, KxedRequestBrowser, KxedResult, KxedUploadOptions, MutationPolicy, WireCall, WireUpdate } from '../protocol'
import type { KxedHooks } from '../extensions'
import { ensureBundle } from '../assets/builtin'
import { FIELD_PREFIX } from '../dom/field-path'
import { DEFAULT_UPLOAD_DEADLINES, type KxedUploadedFile, type UploadDeadlines, type UploadTransport } from '../transports/upload'

function isUploadGoneError(error: unknown): boolean {
  return error instanceof Error && error.name === 'LivecellUploadGoneError'
}

const FIELD_APPEND = '$field.append'

export interface KxedRequestHost {
  capabilities(): Promise<KxedCapabilities>
  currentPage(): string
  dispatch(request: DispatchRequest): Promise<KxedResult>
  remount(): Promise<boolean>
}

export class KxedRequests implements KxedRequestBrowser {
  private uploadDeadlines: UploadDeadlines = DEFAULT_UPLOAD_DEADLINES
  private uploads: UploadTransport | null = null
  private generation = 0

  constructor(
    private readonly host: KxedRequestHost,
    private readonly hooks: KxedHooks,
  ) {}

  private uploadTransport(): UploadTransport {
    if (!this.uploads) {
      const factory = typeof window !== 'undefined' ? window.Kxed?.createUploadTransport : undefined
      if (!factory) throw new Error('Livecell upload requires kxed-upload.js')
      this.uploads = factory(() => this.uploadDeadlines)
    }
    return this.uploads
  }

  get() {
    return this.host.capabilities()
  }

  query(request: KxedQueryRequest) {
    return this.dispatch({ kind: 'query', transport: 'query', updates: [], calls: this.calls(request.calls) })
  }

  post(request: KxedMutationRequest) {
    return this.mutate(request, 'post')
  }

  websocket(request: KxedMutationRequest) {
    return this.mutate(request, 'websocket')
  }

  call(method: string, params: readonly unknown[] = [], options: KxedCallOptions = {}) {
    return this.mutate({ calls: [{ method, params, metadata: options.metadata }] }, options.transport || 'auto')
  }

  update(path: string, value: unknown, options: KxedMutationOptions = {}) {
    return this.mutate({ updates: [{ path, value }] }, options.transport || 'auto')
  }

  batch(request: KxedMutationRequest, options: KxedMutationOptions = {}) {
    return this.mutate(request, options.transport || 'auto')
  }

  upload(field: string, files: FileList | readonly File[], options: KxedUploadOptions = {}) {
    return this.uploadOnce(field, files, options, true)
  }

  abortUploads() {
    this.generation += 1
    this.uploads?.stop()
  }

  private async uploadOnce(field: string, files: FileList | readonly File[], options: KxedUploadOptions, allowRetry: boolean): Promise<KxedResult> {
    if (!field) throw new Error('Livecell upload field is required')
    if (options.append && !field.startsWith(FIELD_PREFIX)) throw new Error('Livecell append upload requires a field: target')
    const selected = Array.from(files)
    if (selected.length === 0) throw new Error('Livecell upload requires at least one file')
    this.hooks.emit('upload.started', { field, files: selected })
    this.refreshUploadDeadlines()
    const uploaded: KxedUploadedFile[] = []
    let committing = false
    // 更新命令总是发往当前页面：站内导航换了页面后再提交，文件会写进新页面的同名字段，所以每一步都核对页面没换。
    const page = this.host.currentPage()
    const samePage = () => page === this.host.currentPage()
    try {
      if (!this.uploads && !window.Kxed?.createUploadTransport) {
        const generation = this.generation
        await ensureBundle('upload')
        if (generation !== this.generation || !samePage()) throw new Error('Livecell upload aborted')
      }
      const endpoints = options.uploadUrl || options.presignUrl ? { uploadUrl: options.uploadUrl, presignUrl: options.presignUrl } : undefined
      const transport = this.uploadTransport()
      for (const file of selected) {
        if (!samePage()) throw new Error('Livecell upload aborted: the page changed')
        uploaded.push(await transport.upload(field, file, options.signal, (detail) => this.hooks.emit('upload.progress', detail), options.direct, endpoints))
      }
      if (!samePage()) throw new Error('Livecell upload aborted: the page changed')
      committing = true
      const result = await this.commitUploads(field, uploaded, options)
      this.hooks.emit('upload.completed', { field, files: uploaded, result })
      return result
    } catch (error) {
      // page_gone 或被进行中的重挂中止：等重挂恢复凭据后重试一次，第二次 Gone 直接失败，避免循环重挂。
      // 导航走后旧页面也回 Gone，这时页面已经换了，重试会把文件传进新页面，所以只在页面没换时重试。
      if (allowRetry && !options.signal?.aborted && isUploadGoneError(error) && samePage() && (await this.host.remount())) {
        return this.uploadOnce(field, files, options, false)
      }
      // 得到 200 的文件已在服务端提交、没有归还接口：写进字段才不会成为只能等存储回收的孤儿。页面换了就不写，宁可留孤儿也不挂到别的记录上。
      const partial = !committing && uploaded.length > 0 && !options.signal?.aborted && !isUploadGoneError(error) && samePage()
      const commitError: unknown = partial
        ? await this.commitUploads(field, uploaded, options).then(
            () => null,
            (failure: unknown) => failure,
          )
        : null
      const rejection = (error as { rejection?: unknown } | null)?.rejection
      this.hooks.emit('upload.failed', { field, error, ...(typeof rejection === 'string' ? { message: rejection } : {}), files: uploaded, committed: partial && commitError === null, commitError })
      throw error
    }
  }

  // 追加在服务端的合并视图上完成：浏览器没有组件 state 里的已有文件，自己拼出的数组会盖掉它们。
  private commitUploads(field: string, uploaded: KxedUploadedFile[], options: KxedUploadOptions) {
    return options.append ? this.call(FIELD_APPEND, [field.slice(FIELD_PREFIX.length), uploaded]) : this.update(field, options.multiple ? uploaded : uploaded[0])
  }

  private refreshUploadDeadlines() {
    this.host.capabilities().then(
      ({ limits }) => {
        if (limits?.upload_idle_timeout_ms && limits.upload_response_timeout_ms) this.uploadDeadlines = { idleMs: limits.upload_idle_timeout_ms, responseMs: limits.upload_response_timeout_ms }
      },
      // 能力体取不到时沿用与服务端默认值对齐的期限，上传本身不依赖这次 GET。
      () => {},
    )
  }

  private mutate(request: KxedMutationRequest, transport: MutationPolicy) {
    return this.dispatch({ kind: 'event', transport, updates: this.updates(request.updates || []), calls: this.calls(request.calls || []) })
  }

  private dispatch(request: DispatchRequest) {
    if (request.calls.length + request.updates.length === 0) return Promise.reject(new Error('Livecell request must contain an update or call'))
    return this.host.dispatch(request)
  }

  private calls(calls: readonly KxedCall[]): WireCall[] {
    return calls.map((call) => ({ method: call.method, params: [...(call.params || [])], metadata: { ...call.metadata } }))
  }

  private updates(updates: readonly WireUpdate[]): WireUpdate[] {
    return updates.map((update) => ({ path: update.path, value: update.value }))
  }
}
