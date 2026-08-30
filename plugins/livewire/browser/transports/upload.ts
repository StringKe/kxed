import type { KxedUploadedFile } from '../api'

export interface UploadProgress {
  field: string
  file: File
  loaded: number
  total: number
  percent: number
}

export class UploadTransport {
  upload(field: string, file: File, signal: AbortSignal | undefined, progress: (detail: UploadProgress) => void): Promise<KxedUploadedFile> {
    return new Promise((resolve, reject) => {
      const root = document.querySelector<HTMLElement>('[data-livewire-page]')
      if (!root) return reject(new Error('Missing Livewire page root'))
      const endpoint = root.dataset.livewireEndpoint || ''
      const page = root.dataset.livewirePage || ''
      const connection = root.dataset.livewireConnection || ''
      const csrf = root.dataset.livewireCsrf || ''
      const revision = root.dataset.livewireRevision || '0'
      if (!endpoint || !page || !connection || !csrf) return reject(new Error('Missing Livewire upload credentials'))
      const request = new XMLHttpRequest()
      const abort = () => request.abort()
      request.open('POST', endpoint + '/upload')
      request.timeout = 120_000
      request.withCredentials = true
      request.setRequestHeader('Content-Type', 'application/octet-stream')
      request.setRequestHeader('X-Kxed-Page', page)
      request.setRequestHeader('X-Kxed-Connection', connection)
      request.setRequestHeader('X-Kxed-Csrf', csrf)
      request.setRequestHeader('X-Kxed-Revision', revision)
      request.setRequestHeader('X-Kxed-Upload-Field', encodeURIComponent(field))
      request.setRequestHeader('X-Kxed-Upload-Name', encodeURIComponent(file.name))
      request.setRequestHeader('X-Kxed-Upload-Type', encodeURIComponent(file.type))
      request.upload.addEventListener('progress', (event) => {
        const total = event.lengthComputable ? event.total : file.size
        progress({ field, file, loaded: event.loaded, total, percent: total > 0 ? Math.min(100, Math.round((event.loaded / total) * 100)) : 0 })
      })
      request.addEventListener('load', () => {
        cleanup()
        if (request.status < 200 || request.status >= 300) return reject(responseError(request))
        try {
          resolve(decodeUploadedFile(request.responseText))
        } catch (error) {
          reject(error)
        }
      })
      request.addEventListener('error', () => {
        cleanup()
        reject(new Error('Livewire upload failed'))
      })
      request.addEventListener('timeout', () => {
        cleanup()
        reject(new Error('Livewire upload timed out'))
      })
      request.addEventListener('abort', () => {
        cleanup()
        reject(new Error('Livewire upload aborted'))
      })
      const cleanup = () => signal?.removeEventListener('abort', abort)
      if (signal?.aborted) return reject(new Error('Livewire upload aborted'))
      signal?.addEventListener('abort', abort, { once: true })
      request.send(file)
    })
  }
}

function decodeUploadedFile(source: string): KxedUploadedFile {
  const value: unknown = JSON.parse(source)
  if (!value || typeof value !== 'object') throw new Error('Invalid Livewire upload response')
  const file = value as Record<string, unknown>
  if (typeof file.token !== 'string' || !file.token || typeof file.name !== 'string' || !file.name || typeof file.content_type !== 'string' || typeof file.size !== 'number' || !Number.isSafeInteger(file.size) || file.size < 0) throw new Error('Invalid Livewire upload response')
  return { token: file.token, name: file.name, content_type: file.content_type, size: file.size }
}

function responseError(request: XMLHttpRequest) {
  try {
    const value = JSON.parse(request.responseText) as { error?: unknown }
    if (typeof value.error === 'string') return new Error(value.error)
  } catch {}
  return new Error('Livewire upload failed with HTTP ' + request.status)
}
