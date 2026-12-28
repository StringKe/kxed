import type { KxedUploadedFile } from '#runtime/protocol/index'
import { retryAfterMs } from './http'

export type { KxedUploadedFile }

export interface UploadProgress {
  field: string
  file: File
  loaded: number
  total: number
  percent: number
}

// idleMs 是发送期两次进度之间的最长间隔，responseMs 是字节交完后等响应的上限。
export interface UploadDeadlines {
  idleMs: number
  responseMs: number
}

// 与服务端默认 server.http.body_idle_timeout 30s、body_timeout 5m 加余量一致；capability 下发后以它为准。
export const DEFAULT_UPLOAD_DEADLINES: UploadDeadlines = { idleMs: 40_000, responseMs: 330_000 }

// 只重试 429 与带 Retry-After 的 503：它们在 handler 执行前拒绝，重发不会重复写入。
const MAX_UPLOAD_RETRIES = 3
const RETRY_BASE_MS = 500
const MAX_RETRY_DELAY_MS = 10_000
const MAX_RETRY_TOTAL_MS = 30_000

// 上传命中已死 page 时，开启恢复的服务端返回 200 + Remount 信号，否则返回 404 + `code: page_gone`；
// 用类型化错误把两者与普通失败区分开，调用方据此触发一次重挂后重试。
export class LivecellUploadGoneError extends Error {
  constructor() {
    super('Livecell page is gone; remount required')
    this.name = 'LivecellUploadGoneError'
  }
}

class UploadTimeoutError extends Error {
  constructor() {
    super('Livecell upload timed out')
  }
}

// 重挂中止（Gone）与空闲超时保留各自错误；其余来源（调用方取消）统一为 aborted。
function abortFailure(reason: unknown): Error {
  return reason instanceof LivecellUploadGoneError || reason instanceof UploadTimeoutError ? reason : new Error('Livecell upload aborted')
}

class UploadRefusal {
  readonly error: Error
  readonly retryAfterMs: number

  constructor(error: Error, retryAfterMs: number) {
    this.error = error
    this.retryAfterMs = retryAfterMs
  }
}

// 服务端只给确知未写入的 revision 冲突带这个 code；handler 之后 page 被替换的 409 重传会重复写入，不在此列。
const REVISION_CONFLICT = 'revision_conflict'
const REVISION_POLL_MS = 50

class RevisionConflict {
  readonly error: Error
  readonly sentRevision: string

  constructor(error: Error, sentRevision: string) {
    this.error = error
    this.sentRevision = sentRevision
  }
}

export interface UploadEndpoints {
  uploadUrl?: string
  presignUrl?: string
}

export class UploadTransport {
  readonly #deadlines: () => UploadDeadlines
  readonly #jitter: () => number
  // stop() 中止它即取消全部在途请求与退避等待，随后换新的供后续上传使用。
  #stopper = new AbortController()

  constructor(deadlines: () => UploadDeadlines = () => DEFAULT_UPLOAD_DEADLINES, jitter: () => number = Math.random) {
    this.#deadlines = deadlines
    this.#jitter = jitter
  }

  async #retrying(signal: AbortSignal | undefined, send: () => Promise<string>): Promise<string> {
    let waited = 0
    let resent = false
    for (let attempt = 0; ; attempt += 1) {
      try {
        return await send()
      } catch (failure) {
        if (failure instanceof RevisionConflict) {
          if (resent || !(await this.#revisionMoved(failure.sentRevision, signal))) throw failure.error
          resent = true
          continue
        }
        if (!(failure instanceof UploadRefusal)) throw failure
        const wait = this.#retryDelay(failure, attempt, waited)
        if (wait === null) throw failure.error
        waited += wait
        await this.#wait(wait, signal)
      }
    }
  }

  #retryDelay(refusal: UploadRefusal, attempt: number, waited: number): number | null {
    if (attempt >= MAX_UPLOAD_RETRIES || refusal.retryAfterMs > MAX_RETRY_DELAY_MS) return null
    const wait = Math.min(Math.round(refusal.retryAfterMs + RETRY_BASE_MS * 2 ** attempt * this.#jitter()), MAX_RETRY_DELAY_MS)
    return waited + wait <= MAX_RETRY_TOTAL_MS ? wait : null
  }

  // 409 可能先于推进 revision 的那条命令的回执到达：等本页 revision 变了再重传，限期内没变就按原错误失败，不拿同一个旧值空耗这次重传。
  async #revisionMoved(sent: string, signal: AbortSignal | undefined): Promise<boolean> {
    for (let waited = 0; waited < MAX_RETRY_DELAY_MS; waited += REVISION_POLL_MS) {
      if (currentRevision() !== sent) return true
      await this.#wait(REVISION_POLL_MS, signal)
    }
    return currentRevision() !== sent
  }

  #wait(ms: number, signal: AbortSignal | undefined): Promise<void> {
    const cancelled = this.#cancellation(signal)
    if (cancelled.aborted) return Promise.reject(abortFailure(cancelled.reason))
    return new Promise((resolve, reject) => {
      const listening = new AbortController()
      const timer = setTimeout(() => {
        listening.abort()
        resolve()
      }, ms)
      const aborted = () => {
        clearTimeout(timer)
        reject(abortFailure(cancelled.reason))
      }
      cancelled.addEventListener('abort', aborted, { once: true, signal: listening.signal })
    })
  }

  // 合并调用方取消与 stop()；reason 保留来源，由 abortFailure 映射成调用方依赖的错误。
  #cancellation(signal: AbortSignal | undefined, ...extra: AbortSignal[]): AbortSignal {
    return AbortSignal.any([this.#stopper.signal, ...extra, ...(signal ? [signal] : [])])
  }

  // 带 progress 时请求体是文件本身（或自定义 Multipart FormData）；直传的授权与回报没有请求体，只带凭据与 extra 头。
  async #attempt(path: string, field: string, file: File, extra: Record<string, string>, signal: AbortSignal | undefined, progress?: (detail: UploadProgress) => void, multipart = false): Promise<string> {
    const { request, revision } = openRequest(path, field)
    if (!multipart) request.setRequestHeader('Content-Type', 'application/octet-stream')
    request.setRequestHeader('X-Kxed-Upload-Name', encodeURIComponent(file.name))
    request.setRequestHeader('X-Kxed-Upload-Type', encodeURIComponent(file.type))
    for (const [name, value] of Object.entries(extra)) request.setRequestHeader(name, value)
    let body: FormData | File | null = progress ? file : null
    if (multipart) {
      body = new FormData()
      body.append('field', field)
      body.append('file', file, file.name)
    }
    const first = progress ? this.#deadlines().idleMs : this.#deadlines().responseMs
    const track = progress && ((arm: (ms: number) => void) => this.#track(request, field, file, progress, arm))
    return this.#send<string>(request, signal, first, body, 'Livecell upload failed', track, (resolve, reject) => settleResponse(request, revision, progress !== undefined, resolve, reject))
  }

  // 空闲期限、取消与监听清理的共用部分；调用方只提供请求、请求体和对 load 的解释。
  #send<T>(request: XMLHttpRequest, signal: AbortSignal | undefined, firstMs: number, body: XMLHttpRequestBodyInit | null, failure: string, track: ((arm: (ms: number) => void) => void) | undefined, loaded: (resolve: (value: T) => void, reject: (error: unknown) => void) => void): Promise<T> {
    return new Promise((resolve, reject) => {
      const timeout = new AbortController()
      const cancelled = this.#cancellation(signal, timeout.signal)
      if (cancelled.aborted) return reject(abortFailure(cancelled.reason))
      let timer: ReturnType<typeof setTimeout> | undefined
      const arm = (ms: number) => {
        clearTimeout(timer)
        timer = setTimeout(() => timeout.abort(new UploadTimeoutError()), ms)
      }
      const listening = new AbortController()
      const cleanup = () => {
        clearTimeout(timer)
        listening.abort()
      }
      track?.(arm)
      request.addEventListener('load', () => {
        cleanup()
        loaded(resolve, reject)
      })
      request.addEventListener('error', () => {
        cleanup()
        reject(new Error(failure))
      })
      request.addEventListener('abort', () => {
        cleanup()
        reject(abortFailure(cancelled.reason))
      })
      cancelled.addEventListener('abort', () => request.abort(), { once: true, signal: listening.signal })
      arm(firstMs)
      request.send(body)
    })
  }

  // 发送期两次进度之间不超过 idleMs，字节交完后等响应不超过 responseMs。
  #track(request: XMLHttpRequest, field: string, file: File, progress: (detail: UploadProgress) => void, arm: (ms: number) => void) {
    request.upload.addEventListener('load', () => arm(this.#deadlines().responseMs))
    request.upload.addEventListener('progress', (event) => {
      arm(this.#deadlines().idleMs)
      const total = event.lengthComputable ? event.total : file.size
      progress({ field, file, loaded: event.loaded, total, percent: total > 0 ? Math.min(100, Math.round((event.loaded / total) * 100)) : 0 })
    })
  }

  // 存储是另一个源：不带 cookie，Content-Type 必须与签进 URL 的一致；存储拒绝时不重试，授权只能用一次。
  #put(grant: DirectGrant, field: string, file: File, signal: AbortSignal | undefined, progress: (detail: UploadProgress) => void): Promise<void> {
    const request = new XMLHttpRequest()
    request.open('PUT', grant.url)
    request.setRequestHeader('Content-Type', grant.content_type)
    return this.#send<void>(
      request,
      signal,
      this.#deadlines().idleMs,
      file,
      'Livecell direct upload failed',
      (arm) => this.#track(request, field, file, progress, arm),
      (resolve, reject) => {
        if (request.status < 200 || request.status >= 300) return reject(new Error('Livecell direct upload failed with HTTP ' + request.status))
        resolve()
      },
    )
  }

  // direct 时字节直接 PUT 到服务端签发的存储 URL：先申请授权，传完再回报 token，换回与中转上传同形的描述。
  async upload(field: string, file: File, signal: AbortSignal | undefined, progress: (detail: UploadProgress) => void, direct = false, endpoints?: UploadEndpoints): Promise<KxedUploadedFile> {
    if (!direct && endpoints?.uploadUrl) {
      return decodeUploadedFile(await this.#retrying(signal, () => this.#attempt(endpoints.uploadUrl!, field, file, {}, signal, progress, true)))
    }
    if (!direct) return decodeUploadedFile(await this.#retrying(signal, () => this.#attempt('/upload', field, file, {}, signal, progress)))
    const presignPath = endpoints?.presignUrl || '/upload/direct'
    const grant = decodeDirectGrant(await this.#retrying(signal, () => this.#attempt(presignPath, field, file, { 'X-Kxed-Upload-Size': String(file.size) }, signal)))
    await this.#put(grant, field, file, signal, progress)
    if (grant.complete_url === '') return { token: grant.token, name: file.name, content_type: grant.content_type || file.type, size: file.size }
    const completePath = grant.complete_url ?? '/upload/direct/complete'
    return decodeUploadedFile(await this.#retrying(signal, () => this.#attempt(completePath, field, file, { 'X-Kxed-Upload-Token': grant.token }, signal)))
  }

  // 服务端按地址下载图片：响应与中转上传同形，拒绝文案同样来自应用。
  async importUrl(field: string, url: string, signal: AbortSignal | undefined): Promise<KxedUploadedFile> {
    return decodeUploadedFile(
      await this.#retrying(signal, () => {
        const { request, revision } = openRequest('/upload/import', field)
        request.setRequestHeader('Content-Type', 'application/json')
        return this.#send<string>(request, signal, this.#deadlines().responseMs, JSON.stringify({ url }), 'Livecell image import failed', undefined, (resolve, reject) => settleResponse(request, revision, true, resolve, reject))
      }),
    )
  }

  // 重挂前中止全部在途上传与退避等待：重挂前 page 的 XHR 已无归属，放任完成只会在共享存储留下孤儿对象。
  stop() {
    const stopped = this.#stopper
    this.#stopper = new AbortController()
    stopped.abort(new LivecellUploadGoneError())
  }
}

// 打开一个带页面凭据与字段名的 POST；revision 是发出时的版本，409 时据它判断页面是否已推进。
function openRequest(path: string, field: string): { request: XMLHttpRequest; revision: string } {
  const root = document.querySelector<HTMLElement>('[data-livecell-page]')
  if (!root) throw new Error('Missing Livecell page root')
  const { livecellEndpoint: endpoint, livecellPage: page, livecellConnection: connection, livecellCsrf: csrf, livecellGuard: guard } = root.dataset
  const revision = root.dataset.livecellRevision ?? '0'
  if (!endpoint || !page || !connection || !csrf) throw new Error('Missing Livecell upload credentials')
  const request = new XMLHttpRequest()
  request.open('POST', path.startsWith('/upload') ? endpoint + path : path)
  request.withCredentials = true
  request.setRequestHeader('X-Kxed-Page', page)
  request.setRequestHeader('X-Kxed-Connection', connection)
  request.setRequestHeader('X-Kxed-Csrf', csrf)
  request.setRequestHeader('X-Kxed-Revision', revision)
  if (guard) request.setRequestHeader('X-Kxed-Guard', guard)
  request.setRequestHeader('X-Kxed-Upload-Field', encodeURIComponent(field))
  return { request, revision }
}

function settleResponse(request: XMLHttpRequest, revision: string, rejectable: boolean, resolve: (value: string) => void, reject: (error: unknown) => void) {
  if ((request.status === 200 || request.status === 404) && uploadGoneSignal(request)) return reject(new LivecellUploadGoneError())
  const retryAfter = request.status === 429 || request.status === 503 ? request.getResponseHeader('Retry-After') : null
  if (request.status === 429 || retryAfter !== null) return reject(new UploadRefusal(responseError(request, false), retryAfterMs(retryAfter)))
  if (request.status < 200 || request.status >= 300) {
    const error = responseError(request, rejectable)
    return reject(request.status === 409 && error.code === REVISION_CONFLICT ? new RevisionConflict(error, revision) : error)
  }
  resolve(request.responseText)
}

// 直传授权：url 与 content_type 由服务端签发，token 在传完后原样回报。
interface DirectGrant {
  url: string
  content_type: string
  token: string
  complete_url?: string
}

function decodeDirectGrant(source: string): DirectGrant {
  const value: unknown = JSON.parse(source)
  const grant = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>
  if (typeof grant.url !== 'string' || !/^https?:\/\//.test(grant.url) || typeof grant.content_type !== 'string' || typeof grant.token !== 'string' || !grant.token) throw new Error('Invalid Livecell direct upload grant')
  const complete_url = typeof grant.complete_url === 'string' ? grant.complete_url : undefined
  return { url: grant.url, content_type: grant.content_type, token: grant.token, complete_url }
}

function decodeUploadedFile(source: string): KxedUploadedFile {
  const value: unknown = JSON.parse(source)
  if (!value || typeof value !== 'object') throw new Error('Invalid Livecell upload response')
  const file = value as Record<string, unknown>
  if (typeof file.token !== 'string' || !file.token || typeof file.name !== 'string' || !file.name || typeof file.content_type !== 'string' || typeof file.size !== 'number' || !Number.isSafeInteger(file.size) || file.size < 0) throw new Error('Invalid Livecell upload response')
  return { token: file.token, name: file.name, content_type: file.content_type, size: file.size }
}

type UploadResponseError = Error & { code?: string; rejection?: string }

// 只有中转上传的 422 文案来自应用 UploadHandler；直传授权与回报的 422 是框架内部英文，不给用户看。
function responseError(request: XMLHttpRequest, rejectable: boolean): UploadResponseError {
  try {
    const value = JSON.parse(request.responseText) as { error?: unknown; message?: unknown }
    const nested = value.error && typeof value.error === 'object' ? (value.error as { code?: unknown; message?: unknown }) : undefined
    const code = typeof value.error === 'string' ? value.error : typeof nested?.code === 'string' ? nested.code : undefined
    const message = typeof value.error === 'string' ? value.message : nested?.message
    if (code !== undefined || nested) {
      const error: UploadResponseError = new Error(typeof message === 'string' && message ? message : 'Livecell upload failed with HTTP ' + request.status)
      if (code !== undefined) error.code = code
      if (rejectable && request.status === 422 && typeof message === 'string' && message) error.rejection = message
      return error
    }
  } catch {}
  return new Error('Livecell upload failed with HTTP ' + request.status)
}

function currentRevision(): string {
  return document.querySelector<HTMLElement>('[data-livecell-page]')?.dataset.livecellRevision ?? '0'
}

function uploadGoneSignal(request: XMLHttpRequest): boolean {
  try {
    const value = JSON.parse(request.responseText) as { effects?: unknown; error?: unknown }
    if (value?.error === 'page_gone') return true
    return Array.isArray(value?.effects) && value.effects.some((effect) => (effect as { kind?: unknown } | null)?.kind === 'remount')
  } catch {
    return false
  }
}
