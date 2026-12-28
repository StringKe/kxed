import { computeBackoffDelay } from './client-types'
import type { ClientState, DatagramClient, PushStreamClient, Unsubscribe } from './client-types'
import type { BidirectionalStreamHandle, NativeWebTransport, NativeWebTransportConstructor, WebTransportClientOptions, WebTransportCloseInfo } from './webtransport-types'

export type { BidirectionalStreamHandle, NativeWebTransport, NativeWebTransportBidirectionalStream, NativeWebTransportConstructor, NativeWebTransportDatagramDuplexStream, WebTransportClientOptions, WebTransportCloseInfo, WebTransportCongestionControl, WebTransportHash } from './webtransport-types'

export class WebTransportClient implements PushStreamClient<unknown>, DatagramClient {
  readonly protocol = 'webtransport'
  readonly url: string
  private currentState: ClientState = 'idle'
  private readonly stateListeners = new Set<(state: ClientState) => void>()
  private readonly messageListeners = new Set<(message: unknown) => void>()
  private readonly uniStreamListeners = new Set<(stream: ReadableStream<Uint8Array>) => void>()
  private readonly datagramListeners = new Set<(bytes: Uint8Array) => void>()
  private readonly errorListeners = new Set<(error: unknown) => void>()
  private readonly setTimer: typeof globalThis.setTimeout
  private readonly clearTimer: typeof globalThis.clearTimeout
  private readonly parseJson: boolean
  private transport: NativeWebTransport | null = null
  private reconnectTimer: ReturnType<typeof globalThis.setTimeout> | null = null
  private attempt = 0
  private generation = 0
  private manualClosed = false

  constructor(private readonly options: WebTransportClientOptions) {
    this.url = options.url
    this.parseJson = options.parseJson ?? true
    this.setTimer = options.setTimeout ?? globalThis.setTimeout.bind(globalThis)
    this.clearTimer = options.clearTimeout ?? globalThis.clearTimeout.bind(globalThis)
  }

  static isSupported(): boolean {
    return typeof (globalThis as { WebTransport?: unknown }).WebTransport === 'function'
  }

  state(): ClientState {
    return this.currentState
  }

  onState(listener: (state: ClientState) => void): Unsubscribe {
    this.stateListeners.add(listener)
    return () => {
      this.stateListeners.delete(listener)
    }
  }

  onMessage(listener: (message: unknown) => void): Unsubscribe {
    this.messageListeners.add(listener)
    return () => {
      this.messageListeners.delete(listener)
    }
  }

  onUnidirectionalStream(listener: (stream: ReadableStream<Uint8Array>) => void): Unsubscribe {
    this.uniStreamListeners.add(listener)
    return () => {
      this.uniStreamListeners.delete(listener)
    }
  }

  onDatagram(listener: (bytes: Uint8Array) => void): Unsubscribe {
    this.datagramListeners.add(listener)
    return () => {
      this.datagramListeners.delete(listener)
    }
  }

  onError(listener: (error: unknown) => void): Unsubscribe {
    this.errorListeners.add(listener)
    return () => {
      this.errorListeners.delete(listener)
    }
  }

  async connect(signal?: AbortSignal): Promise<void> {
    if (this.currentState === 'connecting' || this.currentState === 'open') return
    if (signal?.aborted) throw signal.reason ?? new DOMException('WebTransport connect aborted', 'AbortError')
    this.manualClosed = false
    this.clearReconnectTimer()
    this.attempt = 0
    this.generation += 1
    await this.openTransport(this.generation, signal)
  }

  async openBidirectionalStream(): Promise<BidirectionalStreamHandle> {
    if (this.currentState !== 'open' || !this.transport) throw new Error('WebTransportClient is not open')
    const stream = await this.transport.createBidirectionalStream()
    const writer = stream.writable.getWriter()
    const reader = stream.readable.getReader()
    const encoder = new TextEncoder()
    return {
      readable: stream.readable,
      writable: stream.writable,
      write: async (chunk: Uint8Array | string) => {
        const bytes = typeof chunk === 'string' ? encoder.encode(chunk) : chunk
        await writer.write(bytes)
      },
      read: () => reader.read(),
      close: async () => {
        try {
          await writer.close()
        } catch {
          // 忽略已关闭写入端
        }
        try {
          await reader.cancel()
        } catch {
          // 忽略已取消读取端
        }
      },
    }
  }

  async sendDatagram(bytes: Uint8Array): Promise<void> {
    if (this.currentState !== 'open' || !this.transport) throw new Error('WebTransportClient is not open')
    const writer = this.transport.datagrams.writable.getWriter()
    try {
      await writer.write(bytes)
    } finally {
      writer.releaseLock()
    }
  }

  close(info?: WebTransportCloseInfo): void {
    if (this.currentState === 'closed') return
    this.manualClosed = true
    this.generation += 1
    this.clearReconnectTimer()
    const current = this.transport
    this.transport = null
    if (current) {
      try {
        current.close(info)
      } catch {
        // 忽略重复关闭异常
      }
    }
    this.setState('closed')
  }

  private async openTransport(gen: number, signal?: AbortSignal): Promise<void> {
    if (gen !== this.generation || this.manualClosed) return
    const Ctor = this.options.WebTransport ?? (globalThis as { WebTransport?: NativeWebTransportConstructor }).WebTransport
    if (typeof Ctor !== 'function') {
      const error = new Error('WebTransport is not supported in this environment')
      this.emitError(error)
      this.setState('closed')
      throw error
    }

    this.setState(this.attempt === 0 ? 'connecting' : 'reconnecting')
    const nativeOptions: Record<string, unknown> = {}
    if (this.options.serverCertificateHashes) nativeOptions.serverCertificateHashes = this.options.serverCertificateHashes
    if (this.options.congestionControl) nativeOptions.congestionControl = this.options.congestionControl
    if (this.options.allowPooling !== undefined) nativeOptions.allowPooling = this.options.allowPooling
    if (this.options.requireUnreliable !== undefined) nativeOptions.requireUnreliable = this.options.requireUnreliable

    const candidate = new Ctor(this.url, Object.keys(nativeOptions).length > 0 ? nativeOptions : undefined)
    this.transport = candidate

    let abortHandler: (() => void) | null = null
    const readyPromise = signal
      ? new Promise<void>((resolve, reject) => {
          abortHandler = () => {
            candidate.close({ closeCode: 0, reason: 'aborted' })
            reject(signal.reason ?? new DOMException('WebTransport connect aborted', 'AbortError'))
          }
          if (signal.aborted) {
            abortHandler()
            return
          }
          signal.addEventListener('abort', abortHandler, { once: true })
          candidate.ready.then(resolve, reject)
        })
      : candidate.ready

    try {
      await readyPromise
      if (abortHandler && signal) signal.removeEventListener('abort', abortHandler)
      if (gen !== this.generation || this.transport !== candidate || this.manualClosed) {
        candidate.close()
        return
      }
      this.attempt = 0
      this.setState('open')
      void this.pumpUnidirectionalStreams(gen, candidate)
      void this.pumpDatagrams(gen, candidate)
      void this.watchClosed(gen, candidate)
    } catch (error) {
      if (abortHandler && signal) signal.removeEventListener('abort', abortHandler)
      if (this.transport === candidate) this.transport = null
      if (gen !== this.generation || this.manualClosed) return
      if (signal?.aborted) {
        this.setState('closed')
        throw error
      }
      this.emitError(error)
      this.scheduleReconnect(gen, error)
    }
  }

  private async watchClosed(gen: number, candidate: NativeWebTransport): Promise<void> {
    let closeError: unknown
    try {
      await candidate.closed
    } catch (error) {
      closeError = error
    }
    if (gen !== this.generation || this.transport !== candidate) return
    this.transport = null
    if (this.manualClosed) {
      this.setState('closed')
      return
    }
    if (closeError) this.emitError(closeError)
    this.scheduleReconnect(gen, closeError ?? new Error('WebTransport closed'))
  }

  private async pumpUnidirectionalStreams(gen: number, candidate: NativeWebTransport): Promise<void> {
    const reader = candidate.incomingUnidirectionalStreams.getReader()
    try {
      while (gen === this.generation && this.transport === candidate) {
        const { done, value } = await reader.read()
        if (done) break
        if (!value) continue
        this.dispatchUnidirectionalStream(gen, value)
      }
    } catch (error) {
      if (gen === this.generation && !this.manualClosed) this.emitError(error)
    } finally {
      reader.releaseLock()
    }
  }

  private dispatchUnidirectionalStream(gen: number, stream: ReadableStream<Uint8Array>): void {
    const hasRaw = this.uniStreamListeners.size > 0
    const hasMsg = this.messageListeners.size > 0
    if (hasRaw && hasMsg) {
      const [rawBranch, msgBranch] = stream.tee()
      for (const listener of this.uniStreamListeners) listener(rawBranch)
      void this.readLineMessages(gen, msgBranch)
    } else if (hasRaw) {
      for (const listener of this.uniStreamListeners) listener(stream)
    } else if (hasMsg) {
      void this.readLineMessages(gen, stream)
    }
  }

  private async readLineMessages(gen: number, stream: ReadableStream<Uint8Array>): Promise<void> {
    const reader = stream.getReader()
    const decoder = new TextDecoder('utf-8')
    let buffer = ''
    try {
      while (gen === this.generation) {
        const { done, value } = await reader.read()
        if (done) break
        if (!value) continue
        buffer += decoder.decode(value, { stream: true })
        const lines = buffer.split(/\r?\n/)
        buffer = lines.pop() ?? ''
        for (const line of lines) {
          if (line.length > 0) this.emitDecodedMessage(line)
        }
      }
      buffer += decoder.decode()
      if (buffer.trim().length > 0 && gen === this.generation) this.emitDecodedMessage(buffer)
    } catch (error) {
      if (gen === this.generation && !this.manualClosed) this.emitError(error)
    } finally {
      reader.releaseLock()
    }
  }

  private emitDecodedMessage(line: string): void {
    let payload: unknown = line
    if (this.parseJson) {
      try {
        payload = JSON.parse(line)
      } catch {
        payload = line
      }
    }
    for (const listener of this.messageListeners) listener(payload)
  }

  private async pumpDatagrams(gen: number, candidate: NativeWebTransport): Promise<void> {
    const reader = candidate.datagrams.readable.getReader()
    try {
      while (gen === this.generation && this.transport === candidate) {
        const { done, value } = await reader.read()
        if (done) break
        if (!value) continue
        for (const listener of this.datagramListeners) listener(value)
      }
    } catch (error) {
      if (gen === this.generation && !this.manualClosed) this.emitError(error)
    } finally {
      reader.releaseLock()
    }
  }

  private scheduleReconnect(gen: number, error: unknown): void {
    if (gen !== this.generation || this.manualClosed || this.reconnectTimer !== null) return
    const policy = this.options.retry
    const maxAttempts = policy?.maxAttempts ?? Number.POSITIVE_INFINITY
    if (this.attempt >= maxAttempts || (policy?.shouldRetry && !policy.shouldRetry(error, this.attempt))) {
      this.setState('closed')
      return
    }
    const delay = computeBackoffDelay(this.attempt, policy)
    this.attempt += 1
    this.setState('reconnecting')
    this.reconnectTimer = this.setTimer(() => {
      this.reconnectTimer = null
      if (gen === this.generation) void this.openTransport(gen)
    }, delay)
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      this.clearTimer(this.reconnectTimer)
      this.reconnectTimer = null
    }
  }

  private setState(next: ClientState): void {
    if (this.currentState === next) return
    this.currentState = next
    for (const listener of this.stateListeners) listener(next)
  }

  private emitError(error: unknown): void {
    for (const listener of this.errorListeners) listener(error)
  }
}

export function createWebTransportClient(options: WebTransportClientOptions): WebTransportClient {
  return new WebTransportClient(options)
}
