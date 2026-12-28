import type { RetryPolicy } from './client-types'

export interface WebTransportHash {
  algorithm: string
  value: BufferSource
}

export type WebTransportCongestionControl = 'default' | 'throughput' | 'low-latency'

export interface WebTransportCloseInfo {
  closeCode?: number
  reason?: string
}

export interface NativeWebTransportBidirectionalStream {
  readonly readable: ReadableStream<Uint8Array>
  readonly writable: WritableStream<Uint8Array>
}

export interface NativeWebTransportDatagramDuplexStream {
  readonly readable: ReadableStream<Uint8Array>
  readonly writable: WritableStream<Uint8Array>
}

export interface NativeWebTransport {
  readonly ready: Promise<void>
  readonly closed: Promise<WebTransportCloseInfo | void>
  readonly datagrams: NativeWebTransportDatagramDuplexStream
  readonly incomingUnidirectionalStreams: ReadableStream<ReadableStream<Uint8Array>>
  createBidirectionalStream(): Promise<NativeWebTransportBidirectionalStream>
  close(closeInfo?: WebTransportCloseInfo): void
}

export type NativeWebTransportConstructor = new (url: string, options?: Record<string, unknown>) => NativeWebTransport

export interface WebTransportClientOptions {
  url: string
  serverCertificateHashes?: WebTransportHash[]
  congestionControl?: WebTransportCongestionControl
  allowPooling?: boolean
  requireUnreliable?: boolean
  retry?: RetryPolicy
  parseJson?: boolean
  WebTransport?: NativeWebTransportConstructor
  setTimeout?: typeof globalThis.setTimeout
  clearTimeout?: typeof globalThis.clearTimeout
}

export interface BidirectionalStreamHandle {
  readonly readable: ReadableStream<Uint8Array>
  readonly writable: WritableStream<Uint8Array>
  write(chunk: Uint8Array | string): Promise<void>
  read(): Promise<ReadableStreamReadResult<Uint8Array>>
  close(): Promise<void>
}
