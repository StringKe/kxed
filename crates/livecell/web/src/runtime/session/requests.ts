import type { DispatchRequest, KxedCall, KxedCallOptions, KxedCapabilities, KxedMutationOptions, KxedMutationRequest, KxedQueryRequest, KxedRequestBrowser, KxedResult, KxedUploadedFile, KxedUploadOnlyOptions, KxedUploadOptions, MutationPolicy, WireCall, WireUpdate } from '#runtime/protocol/index'
import type { KxedHooks } from '#runtime/behavior/hooks'
import { ensureBundle } from '#runtime/transport/bundles'
import { FIELD_PREFIX } from '#runtime/dom/field-path'
import { DEFAULT_UPLOAD_DEADLINES, type UploadDeadlines, type UploadTransport } from '#runtime/transport/upload'

function isUploadGoneError(error: unknown): boolean {
  return error instanceof Error && error.name === 'LivecellUploadGoneError'
}

function copyCalls(calls: readonly KxedCall[]): WireCall[] {
  return calls.map((call) => ({ method: call.method, params: [...(call.params ?? [])], metadata: { ...call.metadata } }))
}

function copyUpdates(updates: readonly WireUpdate[]): WireUpdate[] {
  return updates.map((update) => ({ path: update.path, value: update.value }))
}

const FIELD_APPEND = '$field.append'

export interface KxedRequestHost {
  capabilities(): Promise<KxedCapabilities>
  currentPage(): string
  dispatch(request: DispatchRequest): Promise<KxedResult>
  remount(): Promise<boolean>
}

export class KxedRequests implements KxedRequestBrowser {
  #uploadDeadlines: UploadDeadlines = DEFAULT_UPLOAD_DEADLINES
  #uploads: UploadTransport | null = null
  #generation = 0
  readonly #host: KxedRequestHost
  readonly #hooks: KxedHooks

  constructor(host: KxedRequestHost, hooks: KxedHooks) {
    this.#host = host
    this.#hooks = hooks
  }

  #uploadTransport(): UploadTransport {
    if (!this.#uploads) {
      const factory = typeof window !== 'undefined' ? window.Kxed?.createUploadTransport : undefined
      if (!factory) throw new Error('Livecell upload requires kxed-upload.js')
      this.#uploads = factory(() => this.#uploadDeadlines)
    }
    return this.#uploads
  }

  async #uploadOnce(field: string, files: FileList | readonly File[], options: KxedUploadOptions, allowRetry: boolean): Promise<KxedResult> {
    if (field && options.append && !field.startsWith(FIELD_PREFIX)) throw new Error('Livecell append upload requires a field: target')
    const selected = this.#startUpload(field, files)
    const uploaded: KxedUploadedFile[] = []
    let committing = false
    const page = this.#host.currentPage()
    try {
      await this.#transferFiles(field, selected, uploaded, options, page)
      committing = true
      const result = await this.#commitUploads(field, uploaded, options)
      this.#hooks.emit('upload.completed', { field, files: uploaded, result })
      return result
    } catch (error) {
      if (allowRetry && (await this.#remounted(error, options.signal, page))) return this.#uploadOnce(field, files, options, false)
      // 得到 200 的文件已在服务端提交、没有归还接口：写进字段才不会成为只能等存储回收的孤儿。页面换了就不写，宁可留孤儿也不挂到别的记录上。
      const partial = !committing && uploaded.length > 0 && !options.signal?.aborted && !isUploadGoneError(error) && page === this.#host.currentPage()
      const commitError: unknown = partial
        ? await this.#commitUploads(field, uploaded, options).then(
            () => null,
            (failure: unknown) => failure,
          )
        : null
      this.#uploadFailed(field, error, uploaded, partial && commitError === null, commitError)
      throw error
    }
  }

  async #uploadOnlyOnce(field: string, files: FileList | readonly File[], options: KxedUploadOnlyOptions, allowRetry: boolean): Promise<KxedUploadedFile[]> {
    const selected = this.#startUpload(field, files)
    const uploaded: KxedUploadedFile[] = []
    const page = this.#host.currentPage()
    try {
      await this.#transferFiles(field, selected, uploaded, options, page)
      this.#hooks.emit('upload.completed', { field, files: uploaded })
      return uploaded
    } catch (error) {
      if (allowRetry && (await this.#remounted(error, options.signal, page))) return this.#uploadOnlyOnce(field, files, options, false)
      this.#uploadFailed(field, error, uploaded, false, null)
      throw error
    }
  }

  async #importOnce(field: string, url: string, signal: AbortSignal | undefined, allowRetry: boolean): Promise<KxedUploadedFile> {
    if (!field) throw new Error('Livecell upload field is required')
    const page = this.#host.currentPage()
    this.#refreshUploadDeadlines()
    try {
      await this.#loadingUploads(page)
      const file = await this.#uploadTransport().importUrl(field, url, signal)
      if (page !== this.#host.currentPage()) throw new Error('Livecell upload aborted: the page changed')
      return file
    } catch (error) {
      if (allowRetry && (await this.#remounted(error, signal, page))) return this.#importOnce(field, url, signal, false)
      throw error
    }
  }

  // 上传分包已经在时返回 null：调用方不多等一拍，请求在同一个任务里发出。
  #loadingUploads(page: string): Promise<void> | null {
    if (this.#uploads || window.Kxed?.createUploadTransport) return null
    const generation = this.#generation
    return ensureBundle('upload').then(() => {
      if (generation !== this.#generation || page !== this.#host.currentPage()) throw new Error('Livecell upload aborted')
    })
  }

  #startUpload(field: string, files: FileList | readonly File[]): File[] {
    if (!field) throw new Error('Livecell upload field is required')
    const selected = Array.from(files)
    if (selected.length === 0) throw new Error('Livecell upload requires at least one file')
    this.#hooks.emit('upload.started', { field, files: selected })
    this.#refreshUploadDeadlines()
    return selected
  }

  // 更新命令总是发往当前页面：站内导航换了页面后再提交，文件会写进新页面的同名字段，所以每一步都核对页面没换。
  // 传完一个就记进 uploaded，中途失败时调用方仍知道哪些已经落到服务端。
  async #transferFiles(field: string, selected: File[], uploaded: KxedUploadedFile[], options: KxedUploadOnlyOptions, page: string) {
    const samePage = () => page === this.#host.currentPage()
    const loading = this.#loadingUploads(page)
    if (loading) await loading
    const endpoints = options.uploadUrl || options.presignUrl ? { uploadUrl: options.uploadUrl, presignUrl: options.presignUrl } : undefined
    const transport = this.#uploadTransport()
    for (const file of selected) {
      if (!samePage()) throw new Error('Livecell upload aborted: the page changed')
      uploaded.push(await transport.upload(field, file, options.signal, (detail) => this.#hooks.emit('upload.progress', detail), options.direct, endpoints))
    }
    if (!samePage()) throw new Error('Livecell upload aborted: the page changed')
  }

  // page_gone 或被进行中的重挂中止：等重挂恢复凭据后重试一次，第二次 Gone 直接失败，避免循环重挂。
  // 导航走后旧页面也回 Gone，这时页面已经换了，重试会把文件传进新页面，所以只在页面没换时重试。
  async #remounted(error: unknown, signal: AbortSignal | undefined, page: string) {
    return !signal?.aborted && isUploadGoneError(error) && page === this.#host.currentPage() && (await this.#host.remount())
  }

  #uploadFailed(field: string, error: unknown, files: KxedUploadedFile[], committed: boolean, commitError: unknown) {
    const rejection = (error as { rejection?: unknown } | null)?.rejection
    this.#hooks.emit('upload.failed', { field, error, ...(typeof rejection === 'string' ? { message: rejection } : {}), files, committed, commitError })
  }

  // 追加在服务端的合并视图上完成：浏览器没有组件 state 里的已有文件，自己拼出的数组会盖掉它们。
  // 单个文件的描述符是对象，服务端把它逐键叠在组件 state 的旧文件上。上传结果不带 url，明写 null 才能盖掉旧文件的访问地址，否则页面和提交的都是旧图。
  #commitUploads(field: string, uploaded: KxedUploadedFile[], options: KxedUploadOptions) {
    if (options.append) return this.call(FIELD_APPEND, [field.slice(FIELD_PREFIX.length), uploaded])
    return this.update(field, options.multiple ? uploaded : { url: null, ...uploaded[0] })
  }

  #refreshUploadDeadlines() {
    this.#host.capabilities().then(
      ({ limits }) => {
        if (limits?.upload_idle_timeout_ms && limits.upload_response_timeout_ms) this.#uploadDeadlines = { idleMs: limits.upload_idle_timeout_ms, responseMs: limits.upload_response_timeout_ms }
      },
      // 能力体取不到时沿用与服务端默认值对齐的期限，上传本身不依赖这次 GET。
      () => {},
    )
  }

  #mutate(request: KxedMutationRequest, transport: MutationPolicy) {
    return this.#dispatch({ kind: 'event', transport, updates: copyUpdates(request.updates ?? []), calls: copyCalls(request.calls ?? []) })
  }

  #dispatch(request: DispatchRequest) {
    if (request.calls.length + request.updates.length === 0) return Promise.reject(new Error('Livecell request must contain an update or call'))
    return this.#host.dispatch(request)
  }

  get() {
    return this.#host.capabilities()
  }

  query(request: KxedQueryRequest) {
    return this.#dispatch({ kind: 'query', transport: 'query', updates: [], calls: copyCalls(request.calls) })
  }

  post(request: KxedMutationRequest) {
    return this.#mutate(request, 'post')
  }

  websocket(request: KxedMutationRequest) {
    return this.#mutate(request, 'websocket')
  }

  call(method: string, params: readonly unknown[] = [], options: KxedCallOptions = {}) {
    return this.#mutate({ calls: [{ method, params, metadata: options.metadata }] }, options.transport ?? 'auto')
  }

  update(path: string, value: unknown, options: KxedMutationOptions = {}) {
    return this.#mutate({ updates: [{ path, value }] }, options.transport ?? 'auto')
  }

  batch(request: KxedMutationRequest, options: KxedMutationOptions = {}) {
    return this.#mutate(request, options.transport ?? 'auto')
  }

  upload(field: string, files: FileList | readonly File[], options: KxedUploadOptions = {}) {
    return this.#uploadOnce(field, files, options, true)
  }

  uploadOnly(field: string, files: FileList | readonly File[], options: KxedUploadOnlyOptions = {}) {
    return this.#uploadOnlyOnce(field, files, options, true)
  }

  importImage(field: string, url: string, options: { signal?: AbortSignal } = {}) {
    return this.#importOnce(field, url, options.signal, true)
  }

  abortUploads() {
    this.#generation += 1
    this.#uploads?.stop()
  }
}
