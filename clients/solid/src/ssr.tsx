import { Show, createContext, createSignal, onMount, useContext, type JSX } from 'solid-js'
import { isServer } from 'solid-js/web'
import type { KxedSsrContext } from './types.js'

export const DEHYDRATED_SCRIPT_ID = '__KXED_DATA__'

export interface RpcCacheScope {
  tenant?: string
  viewerId?: string
  buildId?: string
}

export interface DehydratedPayload {
  scope?: RpcCacheScope
  context?: Partial<KxedSsrContext>
  queries?: Record<string, unknown>
  calls?: Record<string, unknown>
  dehydrated?: Record<string, unknown>
}

export interface SsrDehydrationStore {
  readonly scope: RpcCacheScope
  readonly context?: KxedSsrContext
  get<T = unknown>(key: string, legacyCallKey?: string): { hit: boolean; value: T | undefined }
  set(key: string, value: unknown, legacyCallKey?: string): void
  consume<T = unknown>(key: string, legacyCallKey?: string): { hit: boolean; value: T | undefined }
  delete(key: string, legacyCallKey?: string): void
  clear(): void
  snapshot(): DehydratedPayload
}

/** 转义脱水 JSON 中的危险字符（< > & \u2028 \u2029），防止 <script> 闭合与 XSS 注入。 */
export function escapeDehydratedJson(value: unknown): string {
  const json = JSON.stringify(value) ?? 'null'
  return json
    .replace(/</g, '\\u003c')
    .replace(/>/g, '\\u003e')
    .replace(/&/g, '\\u0026')
    .replace(/\u2028/g, '\\u2028')
    .replace(/\u2029/g, '\\u2029')
}

function stableSortValue(value: unknown): unknown {
  if (value === null || typeof value !== 'object') return value
  if (Array.isArray(value)) return value.map(stableSortValue)
  const record = value as Record<string, unknown>
  const sorted: Record<string, unknown> = {}
  for (const key of Object.keys(record).sort()) {
    const child = record[key]
    if (child !== undefined) {
      sorted[key] = stableSortValue(child)
    }
  }
  return sorted
}

export function canonicalJson(value: unknown): string {
  if (value === undefined) return 'null'
  return JSON.stringify(stableSortValue(value))
}

/** 生成与 `WebSsrPlugin` `__kxed_ssr_call` 一致的调用键 (`name + ":" + canonicalInputJson`)。 */
export function buildSsrCallKey(name: string, input?: unknown): string {
  return `${name}:${canonicalJson(input)}`
}

/** 按 (tenant, viewer_id, build_id, name, canonicalInput) 生成隔离缓存键，杜绝跨租户/跨用户/跨版本串号。 */
export function buildRpcCacheKey(params: {
  name: string
  input?: unknown
  tenant?: string
  viewerId?: string
  buildId?: string
}): string {
  const tenant = params.tenant ?? ''
  const viewerId = params.viewerId ?? ''
  const buildId = params.buildId ?? ''
  return `${tenant}\u0000${viewerId}\u0000${buildId}\u0000${params.name}\u0000${canonicalJson(params.input)}`
}

export function scopeMatches(expected: RpcCacheScope, actual: RpcCacheScope): boolean {
  return (
    (expected.tenant ?? '') === (actual.tenant ?? '') &&
    (expected.viewerId ?? '') === (actual.viewerId ?? '') &&
    (expected.buildId ?? '') === (actual.buildId ?? '')
  )
}

export function sanitizeSsrContext(context?: KxedSsrContext): Partial<KxedSsrContext> | undefined {
  if (!context) return undefined
  return {
    locale: context.locale,
    fallbackLocale: context.fallbackLocale,
    tenant: context.tenant,
    viewer: context.viewer,
    flags: context.flags,
    traceId: context.traceId,
    buildId: context.buildId,
    apiVersion: context.apiVersion,
    plugins: context.plugins,
  }
}

export function createSsrDehydrationStore(options: {
  scope?: RpcCacheScope
  context?: KxedSsrContext
  initialQueries?: Record<string, unknown>
  initialCalls?: Record<string, unknown>
} = {}): SsrDehydrationStore {
  const entries = new Map<string, unknown>(Object.entries(options.initialQueries ?? {}))
  const calls = new Map<string, unknown>(Object.entries(options.initialCalls ?? {}))
  const consumed = new Set<string>()
  const scope: RpcCacheScope = {
    tenant: options.scope?.tenant ?? options.context?.tenant,
    viewerId: options.scope?.viewerId ?? options.context?.viewer?.id,
    buildId: options.scope?.buildId ?? options.context?.buildId,
  }

  return {
    scope,
    context: options.context,
    get<T = unknown>(key: string, legacyCallKey?: string) {
      if (entries.has(key)) return { hit: true, value: entries.get(key) as T }
      if (legacyCallKey && calls.has(legacyCallKey)) {
        return { hit: true, value: calls.get(legacyCallKey) as T }
      }
      return { hit: false, value: undefined }
    },
    set(key: string, value: unknown, legacyCallKey?: string) {
      entries.set(key, value)
      if (legacyCallKey) calls.set(legacyCallKey, value)
      consumed.delete(key)
      if (legacyCallKey) consumed.delete(legacyCallKey)
    },
    consume<T = unknown>(key: string, legacyCallKey?: string) {
      if (entries.has(key) && !consumed.has(key)) {
        consumed.add(key)
        return { hit: true, value: entries.get(key) as T }
      }
      if (legacyCallKey && calls.has(legacyCallKey) && !consumed.has(legacyCallKey)) {
        consumed.add(legacyCallKey)
        return { hit: true, value: calls.get(legacyCallKey) as T }
      }
      return { hit: false, value: undefined }
    },
    delete(key: string, legacyCallKey?: string) {
      entries.delete(key)
      consumed.delete(key)
      if (legacyCallKey) {
        calls.delete(legacyCallKey)
        consumed.delete(legacyCallKey)
      }
    },
    clear() {
      entries.clear()
      calls.clear()
      consumed.clear()
    },
    snapshot(): DehydratedPayload {
      const queries: Record<string, unknown> = {}
      for (const [key, value] of entries.entries()) {
        queries[key] = value
      }
      const callRecord: Record<string, unknown> = {}
      for (const [key, value] of calls.entries()) {
        callRecord[key] = value
      }
      const safeContext = sanitizeSsrContext(options.context)
      return {
        scope,
        ...(safeContext ? { context: safeContext } : {}),
        queries,
        calls: callRecord,
      }
    },
  }
}

function escapeHtmlAttr(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
}

/** 生成用于注入 SSR HTML 的脱水脚本标签（支持 cspNonce 且自动剔除 serverOnly 敏感凭证）。 */
export function createSsrDehydrationScript(store: SsrDehydrationStore, cspNonce?: string): string {
  const nonceAttr = cspNonce ? ` nonce="${escapeHtmlAttr(cspNonce)}"` : ''
  const payload = escapeDehydratedJson(store.snapshot())
  return `<script id="${DEHYDRATED_SCRIPT_ID}" type="application/json"${nonceAttr}>${payload}</script>`
}

let clientDehydrationCache: SsrDehydrationStore | null = null

/** 从浏览器 DOM 的 `<script id="__KXED_DATA__">` 读取脱水数据，兼容 `{ queries }` 与 `WebSsrPlugin` `{ context, calls }`。 */
export function readSsrDehydration(doc?: { getElementById(id: string): { textContent: string | null } | null }): SsrDehydrationStore | null {
  if (typeof document === 'undefined' && !doc) return null
  if (clientDehydrationCache && !doc) return clientDehydrationCache

  const targetDoc = doc ?? document
  const el = targetDoc.getElementById(DEHYDRATED_SCRIPT_ID)
  if (!el?.textContent) return null

  try {
    const parsed = JSON.parse(el.textContent) as Partial<DehydratedPayload>
    const context = parsed.context as KxedSsrContext | undefined
    const scope: RpcCacheScope = parsed.scope ?? {
      tenant: context?.tenant,
      viewerId: context?.viewer?.id,
      buildId: context?.buildId,
    }
    const store = createSsrDehydrationStore({
      scope,
      context,
      initialQueries: parsed.queries ?? {},
      initialCalls: parsed.calls ?? {},
    })
    if (!doc) {
      clientDehydrationCache = store
    }
    return store
  } catch {
    return null
  }
}

export function clearClientDehydrationCache(): void {
  clientDehydrationCache?.clear()
  clientDehydrationCache = null
}

export interface SsrContextValue {
  context?: KxedSsrContext
  store: SsrDehydrationStore
}

const SsrContext = createContext<SsrContextValue>()

export interface SsrContextProviderProps {
  context?: KxedSsrContext
  store?: SsrDehydrationStore
  children: JSX.Element
}

/** 绑定单次请求隔离的 SSR 上下文与脱水缓存，严禁跨请求共享可变全局状态。 */
export function SsrContextProvider(props: SsrContextProviderProps): JSX.Element {
  const store =
    props.store ??
    createSsrDehydrationStore({
      context: props.context,
    })
  return <SsrContext.Provider value={{ context: props.context, store }}>{props.children}</SsrContext.Provider>
}

export function useSsrContext(): SsrContextValue | undefined {
  const ctx = useContext(SsrContext)
  if (ctx) return ctx
  if (!isServer) {
    const store = readSsrDehydration()
    if (store) {
      return { context: store.context, store }
    }
  }
  return undefined
}

export interface ClientOnlyProps {
  fallback?: JSX.Element
  children: JSX.Element | (() => JSX.Element)
}

/** 仅在客户端挂载后渲染子节点的保护组件（供 PixiJS 画布等纯浏览器能力兼容 Web SSR）。 */
export function ClientOnly(props: ClientOnlyProps): JSX.Element {
  const [mounted, setMounted] = createSignal(false)

  onMount(() => {
    setMounted(true)
  })

  return (
    <Show when={!isServer && mounted()} fallback={props.fallback}>
      {typeof props.children === 'function' ? props.children() : props.children}
    </Show>
  )
}
