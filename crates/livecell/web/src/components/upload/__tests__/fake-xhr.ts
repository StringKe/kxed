import { vi } from 'vite-plus/test'
import { defined } from '#tests/defined'

type ProgressListener = (event?: { lengthComputable: boolean; loaded: number; total: number }) => void

// 只记录请求内容、由用例手动触发回应的 XHR 替身。
export class FakeXhr {
  method?: string
  url?: string
  body?: unknown
  status?: number
  responseText?: string
  responseHeaders: Record<string, string> = {}
  headers: Record<string, string> = {}
  listeners: Record<string, () => void> = {}
  uploadListeners: Record<string, ProgressListener> = {}
  upload = {
    addEventListener: (name: string, handler: ProgressListener) => {
      this.uploadListeners[name] = handler
    },
  }

  open(method: string, url: string) {
    this.method = method
    this.url = url
  }

  setRequestHeader(name: string, value: string) {
    this.headers[name] = value
  }

  getResponseHeader(name: string) {
    return this.responseHeaders[name.toLowerCase()] ?? null
  }

  addEventListener(name: string, handler: () => void) {
    this.listeners[name] = handler
  }

  send(body?: unknown) {
    this.body = body
  }

  abort() {
    this.fire('abort')
  }

  fire(name: string) {
    defined(this.listeners[name], `${name} 监听器`)()
  }

  progress(event?: Parameters<ProgressListener>[0]) {
    defined(this.uploadListeners.progress, '上传进度监听器')(event)
  }
}

// 换掉全局 XMLHttpRequest；at 取第几个已发出的请求，缺省是最后一个。
export function stubXhr() {
  const sent: FakeXhr[] = []
  vi.stubGlobal(
    'XMLHttpRequest',
    class extends FakeXhr {
      override send(body?: unknown) {
        super.send(body)
        sent.push(this)
      }
    },
  )
  return { sent, at: (index = -1) => defined(sent.at(index), '上传请求') }
}

export class FakeEvent {
  type: string
  detail: unknown

  constructor(type: string, options: { detail?: unknown } = {}) {
    this.type = type
    this.detail = options.detail
  }
}
