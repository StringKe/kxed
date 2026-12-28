import { composeClient, ComposedClient } from './compose'
import { createHttpClient, HttpClient, HttpClientError } from './http-client'
import { ClientRegistry } from './pool'
import { createSseClient, SseClient, SseHttpError } from '#runtime/transport/sse-client'
import { SseParser } from '#runtime/transport/sse-parser'
import { createWebTransportClient, WebTransportClient } from '#runtime/transport/webtransport-client'
import { createWsClient, WsClient } from './ws-client'

export { computeBackoffDelay, isPooledHandle, parseRetryAfterMs, resolveHeaders } from '#runtime/transport/client-types'
export type { BaseClient, BidirectionalClient, ClientState, CommandRequestOptions, CommandTransportClient, DatagramClient, HeaderMap, HeadersProvider, PooledClientHandle, PushStreamClient, RetryPolicy, SseEvent, Unsubscribe } from '#runtime/transport/client-types'

export { SseParser } from '#runtime/transport/sse-parser'
export type { SseParserCallbacks } from '#runtime/transport/sse-parser'

export { buildPoolKey, ClientRegistry } from './pool'
export type { ClientRegistryOptions, PoolKeyParts } from './pool'

export { createHttpClient, HttpClient, HttpClientError } from './http-client'
export type { HttpClientOptions, HttpRequestOptions, HttpStreamHandle, HttpStreamHandlers, HttpStreamOptions } from './http-client'

export { createSseClient, SseClient, SseHttpError } from '#runtime/transport/sse-client'
export type { SseClientOptions } from '#runtime/transport/sse-client'

export { createWsClient, WsClient } from './ws-client'
export type { WsClientOptions } from './ws-client'

export { createWebTransportClient, WebTransportClient } from '#runtime/transport/webtransport-client'
export type { BidirectionalStreamHandle, NativeWebTransport, NativeWebTransportBidirectionalStream, NativeWebTransportConstructor, NativeWebTransportDatagramDuplexStream, WebTransportClientOptions, WebTransportCloseInfo, WebTransportCongestionControl, WebTransportHash } from '#runtime/transport/webtransport-client'

export { composeClient, ComposedClient } from './compose'
export type { ClientSlot, ComposedClientOptions } from './compose'

export const clients = new ClientRegistry()

export const kxedClients = Object.freeze({
  HttpClient,
  SseClient,
  WsClient,
  WebTransportClient,
  ClientRegistry,
  ComposedClient,
  composeClient,
  createHttpClient,
  createSseClient,
  createWsClient,
  createWebTransportClient,
  SseParser,
  HttpClientError,
  SseHttpError,
  clients,
  registry: clients,
  acquire: clients.acquire.bind(clients),
  createStandalone: clients.createStandalone.bind(clients),
  has: clients.has.bind(clients),
  refCount: clients.refCount.bind(clients),
  size: clients.size.bind(clients),
  closeAll: clients.closeAll.bind(clients),
})

export type KxedClientsApi = typeof kxedClients
