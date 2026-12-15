import { escape as escapeHtmlAttr } from 'es-toolkit/string'
import { Show, createContext, createSignal, getOwner, onSettled, useContext } from 'solid-js'
import { isServer, type JSX } from '@solidjs/web'
import {
  buildRpcCacheKey,
  buildSsrCallKey,
  canonicalJson,
  createSsrHostTransport,
  escapeDehydratedJson,
  scopeMatches,
  type RpcCacheScope,
  type SsrHostCallFn,
} from './ssr_codec.js'
import type { KxedSsrContext } from './types.js'

export {
  buildRpcCacheKey,
  buildSsrCallKey,
  canonicalJson,
  createSsrHostTransport,
  escapeDehydratedJson,
  scopeMatches,
  type RpcCacheScope,
  type SsrHostCallFn,
}

export const DEHYDRATED_SCRIPT_ID = '__KXED_DATA__'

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
  store?: SsrDehydrationStore
}

const SsrContext = createContext<SsrContextValue | null>(null)

export interface SsrContextProviderProps {
  context?: KxedSsrContext
  store?: SsrDehydrationStore
  children: JSX.Element
}

/** 绑定单次请求隔离的 SSR 上下文与可选脱水缓存，严禁跨请求共享可变全局状态。 */
export function SsrContextProvider(props: SsrContextProviderProps): JSX.Element {
  const value: SsrContextValue = {
    get context() {
      return props.context
    },
    get store() {
      return props.store
    },
  }
  return <SsrContext value={value}>{props.children}</SsrContext>
}

export function useSsrContext(): SsrContextValue | undefined {
  const ctx = getOwner() ? useContext(SsrContext) : null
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

  onSettled(() => {
    setMounted(true)
  })

  return (
    <Show when={!isServer && mounted()} fallback={props.fallback}>
      {resolveClientOnlyChildren(props.children)}
    </Show>
  )
}

// props.children 是 getter，每读一次就把子组件重新创建一遍，所以这里只读一次。
function resolveClientOnlyChildren(children: ClientOnlyProps['children']): JSX.Element {
  return typeof children === 'function' ? children() : children
}
