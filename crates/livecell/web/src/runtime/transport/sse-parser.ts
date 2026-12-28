import type { SseEvent } from './client-types'

export interface SseParserCallbacks {
  onEvent: (event: SseEvent) => void
  onRetry?: (retryMs: number) => void
  onComment?: (comment: string) => void
}

export class SseParser {
  readonly #callbacks: SseParserCallbacks
  readonly #decoder = new TextDecoder('utf-8')
  #buffer = ''
  #started = false
  #pendingCR = false
  #eventType = ''
  #dataLines: string[] = []
  #lastEventId = ''
  #hasEventId = false
  #pendingRetry: number | undefined

  constructor(callbacks: SseParserCallbacks) {
    this.#callbacks = callbacks
  }

  #consumeText(text: string): void {
    let start = 0
    for (let i = 0; i < text.length; i += 1) {
      const code = text.charCodeAt(i)
      if (code === 10 || code === 13) {
        const line = this.#buffer + text.slice(start, i)
        this.#buffer = ''
        this.#processLine(line)
        if (code === 13) {
          if (i + 1 < text.length) {
            if (text.charCodeAt(i + 1) === 10) i += 1
          } else {
            this.#pendingCR = true
          }
        }
        start = i + 1
      }
    }
    if (start < text.length) this.#buffer += text.slice(start)
  }

  #processLine(line: string): void {
    if (line === '') {
      this.#dispatchIfPending()
      return
    }
    if (line.startsWith(':')) {
      this.#callbacks.onComment?.(line.slice(1).trimStart())
      return
    }
    const colon = line.indexOf(':')
    const field = colon === -1 ? line : line.slice(0, colon)
    let value = colon === -1 ? '' : line.slice(colon + 1)
    if (value.startsWith(' ')) value = value.slice(1)

    if (field === 'event') {
      this.#eventType = value
    } else if (field === 'data') {
      this.#dataLines.push(value)
    } else if (field === 'id') {
      if (!value.includes('\0')) {
        this.#lastEventId = value
        this.#hasEventId = true
      }
    } else if (field === 'retry') {
      if (/^\d+$/.test(value)) {
        const ms = Number.parseInt(value, 10)
        this.#pendingRetry = ms
        this.#callbacks.onRetry?.(ms)
      }
    }
  }

  #dispatchIfPending(): void {
    if (this.#dataLines.length === 0) {
      this.#eventType = ''
      this.#hasEventId = false
      this.#pendingRetry = undefined
      return
    }
    const event: SseEvent = {
      event: this.#eventType || 'message',
      data: this.#dataLines.join('\n'),
    }
    if (this.#hasEventId || this.#lastEventId !== '') event.id = this.#lastEventId
    if (this.#pendingRetry !== undefined) event.retry = this.#pendingRetry
    this.#eventType = ''
    this.#dataLines = []
    this.#hasEventId = false
    this.#pendingRetry = undefined
    this.#callbacks.onEvent(event)
  }

  feed(chunk: string | Uint8Array): void {
    let text = typeof chunk === 'string' ? chunk : this.#decoder.decode(chunk, { stream: true })
    if (!this.#started) {
      this.#started = true
      if (text.startsWith('\uFEFF')) text = text.slice(1)
    }
    if (this.#pendingCR) {
      this.#pendingCR = false
      if (text.startsWith('\n')) text = text.slice(1)
    }
    if (text.length === 0) return
    this.#consumeText(text)
  }

  flush(): void {
    const tail = this.#decoder.decode()
    if (tail) this.#consumeText(tail)
    if (this.#buffer.length > 0) {
      this.#processLine(this.#buffer)
      this.#buffer = ''
    }
    this.#dispatchIfPending()
  }

  reset(): void {
    this.#buffer = ''
    this.#started = false
    this.#pendingCR = false
    this.#eventType = ''
    this.#dataLines = []
    this.#hasEventId = false
    this.#pendingRetry = undefined
  }

  getLastEventId(): string {
    return this.#lastEventId
  }

  setLastEventId(id: string): void {
    this.#lastEventId = id
  }
}
