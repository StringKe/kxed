import { retryAfterMs } from './http'

// 一次上传成功后服务端回执的文件描述，token 是后续引用该文件的唯一句柄。
export interface KxedUploadedFile {
  token: string
  name: string
  content_type: string
  size: number
}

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

class UploadRefusal {
  constructor(
    readonly error: Error,
    readonly retryAfterMs: number,
  ) {}
}

export class UploadTransport {
  private readonly active = new Set<XMLHttpRequest>()
  private readonly replaced = new WeakSet<XMLHttpRequest>()
  private readonly waiting = new Set<() => void>()

  constructor(
    private readonly deadlines: () => UploadDeadlines = () => DEFAULT_UPLOAD_DEADLINES,
    private readonly jitter: () => number = Math.random,
  ) {}

  async upload(field: string, file: File, signal: AbortSignal | undefined, progress: (detail: UploadProgress) => void): Promise<KxedUploadedFile> {
    let waited = 0
    for (let attempt = 0; ; attempt += 1) {
      try {
        return await this.attempt(field, file, signal, progress)
      } catch (failure) {
        if (!(failure instanceof UploadRefusal)) throw failure
        const wait = this.retryDelay(failure, attempt, waited)
        if (wait === null) throw failure.error
        waited += wait
        await this.wait(wait, signal)
      }
    }
  }

  // 重挂前中止全部在途上传与退避等待：旧 page 的 XHR 已无归属，放任完成只会在共享存储留下孤儿对象。
  stop() {
    for (const request of this.active) {
      this.replaced.add(request)
      request.abort()
    }
    this.active.clear()
    for (const cancel of this.waiting) cancel()
  }

  private retryDelay(refusal: UploadRefusal, attempt: number, waited: number): number | null {
    if (attempt >= MAX_UPLOAD_RETRIES || refusal.retryAfterMs > MAX_RETRY_DELAY_MS) return null
    const wait = Math.min(Math.round(refusal.retryAfterMs + RETRY_BASE_MS * 2 ** attempt * this.jitter()), MAX_RETRY_DELAY_MS)
    return waited + wait <= MAX_RETRY_TOTAL_MS ? wait : null
  }

  private wait(ms: number, signal: AbortSignal | undefined): Promise<void> {
    if (signal?.aborted) return Promise.reject(new Error('Livecell upload aborted'))
    return new Promise((resolve, reject) => {
      const finish = (error?: Error) => {
        clearTimeout(timer)
        this.waiting.delete(cancel)
        signal?.removeEventListener('abort', aborted)
        if (error) reject(error)
        else resolve()
      }
      const cancel = () => finish(new LivecellUploadGoneError())
      const aborted = () => finish(new Error('Livecell upload aborted'))
      const timer = setTimeout(() => finish(), ms)
      this.waiting.add(cancel)
      signal?.addEventListener('abort', aborted, { once: true })
    })
  }

  private attempt(field: string, file: File, signal: AbortSignal | undefined, progress: (detail: UploadProgress) => void): Promise<KxedUploadedFile> {
    return new Promise((resolve, reject) => {
      const root = document.querySelector<HTMLElement>('[data-livecell-page]')
      if (!root) return reject(new Error('Missing Livecell page root'))
      const endpoint = root.dataset.livecellEndpoint || ''
      const page = root.dataset.livecellPage || ''
      const connection = root.dataset.livecellConnection || ''
      const csrf = root.dataset.livecellCsrf || ''
      const revision = root.dataset.livecellRevision || '0'
      const guard = root.dataset.livecellGuard || ''
      if (!endpoint || !page || !connection || !csrf) return reject(new Error('Missing Livecell upload credentials'))
      const request = new XMLHttpRequest()
      const abort = () => request.abort()
      let timer: ReturnType<typeof setTimeout> | undefined
      let timedOut = false
      const arm = (ms: number) => {
        clearTimeout(timer)
        timer = setTimeout(() => {
          timedOut = true
          request.abort()
        }, ms)
      }
      this.active.add(request)
      request.open('POST', endpoint + '/upload')
      request.withCredentials = true
      request.setRequestHeader('Content-Type', 'application/octet-stream')
      request.setRequestHeader('X-Kxed-Page', page)
      request.setRequestHeader('X-Kxed-Connection', connection)
      request.setRequestHeader('X-Kxed-Csrf', csrf)
      request.setRequestHeader('X-Kxed-Revision', revision)
      if (guard) request.setRequestHeader('X-Kxed-Guard', guard)
      request.setRequestHeader('X-Kxed-Upload-Field', encodeURIComponent(field))
      request.setRequestHeader('X-Kxed-Upload-Name', encodeURIComponent(file.name))
      request.setRequestHeader('X-Kxed-Upload-Type', encodeURIComponent(file.type))
      request.upload.addEventListener('load', () => arm(this.deadlines().responseMs))
      request.upload.addEventListener('progress', (event) => {
        arm(this.deadlines().idleMs)
        const total = event.lengthComputable ? event.total : file.size
        progress({ field, file, loaded: event.loaded, total, percent: total > 0 ? Math.min(100, Math.round((event.loaded / total) * 100)) : 0 })
      })
      request.addEventListener('load', () => {
        cleanup()
        if ((request.status === 200 || request.status === 404) && uploadGoneSignal(request)) return reject(new LivecellUploadGoneError())
        const retryAfter = request.status === 429 || request.status === 503 ? request.getResponseHeader('Retry-After') : null
        if (request.status === 429 || retryAfter !== null) return reject(new UploadRefusal(responseError(request), retryAfterMs(retryAfter)))
        if (request.status < 200 || request.status >= 300) return reject(responseError(request))
        try {
          resolve(decodeUploadedFile(request.responseText))
        } catch (error) {
          reject(error)
        }
      })
      request.addEventListener('error', () => {
        cleanup()
        reject(new Error('Livecell upload failed'))
      })
      request.addEventListener('abort', () => {
        cleanup()
        if (timedOut) return reject(new Error('Livecell upload timed out'))
        // 重挂中止的上传与 Gone 同类：旧 page 已作废，调用方等重挂结束后对新 page 重传。
        reject(this.replaced.has(request) ? new LivecellUploadGoneError() : new Error('Livecell upload aborted'))
      })
      const cleanup = () => {
        clearTimeout(timer)
        this.active.delete(request)
        signal?.removeEventListener('abort', abort)
      }
      if (signal?.aborted) {
        this.active.delete(request)
        return reject(new Error('Livecell upload aborted'))
      }
      signal?.addEventListener('abort', abort, { once: true })
      arm(this.deadlines().idleMs)
      request.send(file)
    })
  }
}

function decodeUploadedFile(source: string): KxedUploadedFile {
  const value: unknown = JSON.parse(source)
  if (!value || typeof value !== 'object') throw new Error('Invalid Livecell upload response')
  const file = value as Record<string, unknown>
  if (typeof file.token !== 'string' || !file.token || typeof file.name !== 'string' || !file.name || typeof file.content_type !== 'string' || typeof file.size !== 'number' || !Number.isSafeInteger(file.size) || file.size < 0) throw new Error('Invalid Livecell upload response')
  return { token: file.token, name: file.name, content_type: file.content_type, size: file.size }
}

function responseError(request: XMLHttpRequest): Error & { code?: string } {
  try {
    const value = JSON.parse(request.responseText) as { error?: unknown; code?: unknown }
    if (typeof value.error === 'string') {
      const error = new Error(value.error) as Error & { code?: string }
      if (typeof value.code === 'string') error.code = value.code
      return error
    }
    if (value.error && typeof value.error === 'object') {
      const detail = value.error as { code?: unknown; message?: unknown }
      const error = new Error(typeof detail.message === 'string' && detail.message ? detail.message : 'Livecell upload failed with HTTP ' + request.status) as Error & { code?: string }
      if (typeof detail.code === 'string') error.code = detail.code
      return error
    }
  } catch {}
  return new Error('Livecell upload failed with HTTP ' + request.status)
}

function uploadGoneSignal(request: XMLHttpRequest): boolean {
  try {
    const value = JSON.parse(request.responseText) as { effects?: unknown; code?: unknown }
    if (value?.code === 'page_gone') return true
    return Array.isArray(value?.effects) && value.effects.some((effect) => (effect as { kind?: unknown } | null)?.kind === 'remount')
  } catch {
    return false
  }
}
