export { computeBackoffDelay, isPooledHandle, parseRetryAfterMs, resolveHeaders } from './types'
export type { BaseClient, BidirectionalClient, ClientState, CommandRequestOptions, CommandTransportClient, DatagramClient, HeaderMap, HeadersProvider, PooledClientHandle, PushStreamClient, RetryPolicy, SseEvent, Unsubscribe } from './types'

export { SseParser } from './sse-parser'
export type { SseParserCallbacks } from './sse-parser'

export { buildPoolKey, ClientRegistry } from './pool'
export type { ClientRegistryOptions, PoolKeyParts } from './pool'

export { createHttpClient, HttpClient, HttpClientError } from './http-client'
export type { HttpClientOptions, HttpRequestOptions, HttpStreamHandle, HttpStreamHandlers, HttpStreamOptions } from './http-client'

export { createSseClient, SseClient, SseHttpError } from './sse-client'
export type { SseClientOptions } from './sse-client'

export { createWsClient, WsClient } from './ws-client'
export type { WsClientOptions } from './ws-client'

export { createWebTransportClient, WebTransportClient } from './webtransport-client'
export type { BidirectionalStreamHandle, NativeWebTransport, NativeWebTransportBidirectionalStream, NativeWebTransportConstructor, NativeWebTransportDatagramDuplexStream, WebTransportClientOptions, WebTransportCloseInfo, WebTransportCongestionControl, WebTransportHash } from './webtransport-client'

export { composeClient, ComposedClient } from './compose'
export type { ClientSlot, ComposedClientOptions } from './compose'
