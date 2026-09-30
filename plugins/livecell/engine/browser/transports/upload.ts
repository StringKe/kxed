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

// 上传命中已死 page 时，开启恢复的服务端返回 200 + Remount 信号，否则返回 404 + `code: page_gone`；
// 用类型化错误把两者与普通失败区分开，调用方据此触发一次重挂后重试。
export class LivecellUploadGoneError extends Error {
  constructor() {
    super('Livecell page is gone; remount required')
    this.name = 'LivecellUploadGoneError'
  }
}

export class UploadTransport {
  private readonly active = new Set<XMLHttpRequest>()
  private readonly replaced = new WeakSet<XMLHttpRequest>()

  upload(field: string, file: File, signal: AbortSignal | undefined, progress: (detail: UploadProgress) => void): Promise<KxedUploadedFile> {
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
      this.active.add(request)
      request.open('POST', endpoint + '/upload')
      request.timeout = 120_000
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
      request.upload.addEventListener('progress', (event) => {
        const total = event.lengthComputable ? event.total : file.size
        progress({ field, file, loaded: event.loaded, total, percent: total > 0 ? Math.min(100, Math.round((event.loaded / total) * 100)) : 0 })
      })
      request.addEventListener('load', () => {
        cleanup()
        if ((request.status === 200 || request.status === 404) && uploadGoneSignal(request)) return reject(new LivecellUploadGoneError())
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
      request.addEventListener('timeout', () => {
        cleanup()
        reject(new Error('Livecell upload timed out'))
      })
      request.addEventListener('abort', () => {
        cleanup()
        // 重挂中止的上传与 Gone 同类：旧 page 已作废，调用方等重挂结束后对新 page 重传。
        reject(this.replaced.has(request) ? new LivecellUploadGoneError() : new Error('Livecell upload aborted'))
      })
      const cleanup = () => {
        this.active.delete(request)
        signal?.removeEventListener('abort', abort)
      }
      if (signal?.aborted) return reject(new Error('Livecell upload aborted'))
      signal?.addEventListener('abort', abort, { once: true })
      request.send(file)
    })
  }

  // 重挂前中止全部在途上传：旧 page 的 XHR 已无归属，放任完成只会在共享存储留下孤儿对象。
  stop() {
    for (const request of this.active) {
      this.replaced.add(request)
      request.abort()
    }
    this.active.clear()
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
