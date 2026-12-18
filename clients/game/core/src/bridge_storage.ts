import type { Accessor } from 'solid-js'
import type { SubAppTransportMode } from '@kxed/solid'
import type { GamePlayerInfo, GameStorageAdapter, GameStorageLike } from './bridge_types.js'

export interface ScopedStorageParams {
  slug: string
  prefix?: string
  getMode: () => SubAppTransportMode
  player: Accessor<GamePlayerInfo>
  localStorage?: GameStorageLike
  requestCapability: <T = unknown>(capability: string, payload?: unknown) => Promise<T>
}

function resolveBrowserStorage(provided?: GameStorageLike): GameStorageLike | undefined {
  if (provided) return provided
  try {
    if (typeof globalThis !== 'undefined' && 'localStorage' in globalThis && globalThis.localStorage) {
      return globalThis.localStorage as unknown as GameStorageLike
    }
  } catch {
    // 隐身模式或受限 iframe 访问 localStorage 可能抛 SecurityError
  }
  return undefined
}

/** 创建带命名空间隔离与无痕模式兜底的游戏存储适配器；登录态自动经宿主桥同步云端存档。 */
export function createScopedGameStorage(params: ScopedStorageParams): GameStorageAdapter {
  const prefix = params.prefix ?? '7p:g'
  const fallbackStore = new Map<string, string>()

  const getScope = () => {
    const p = params.player()
    return !p.isGuest && p.playerId ? `u_${p.playerId}` : 'guest'
  }

  const getPrefix = () => `${prefix}:${params.slug}:${getScope()}:`
  const fullKey = (key: string) => `${getPrefix()}${key}`
  const shouldUseCloud = () => params.getMode() !== 'standalone' && !params.player().isGuest

  const readLocalRaw = (k: string): string | null => {
    const store = resolveBrowserStorage(params.localStorage)
    if (store) {
      try {
        const val = store.getItem(k)
        if (val !== null) return val
      } catch {
        // 回落内存缓存
      }
    }
    return fallbackStore.get(k) ?? null
  }

  const writeLocalRaw = (k: string, serialized: string): void => {
    fallbackStore.set(k, serialized)
    const store = resolveBrowserStorage(params.localStorage)
    if (!store) return
    try {
      store.setItem(k, serialized)
    } catch {
      // 无痕模式或配额溢出时保留内存兜底
    }
  }

  const removeLocalRaw = (k: string): void => {
    fallbackStore.delete(k)
    const store = resolveBrowserStorage(params.localStorage)
    if (!store) return
    try {
      store.removeItem(k)
    } catch {
      // ignore storage errors
    }
  }

  const clearLocalScope = (): void => {
    const scopePrefix = getPrefix()
    for (const k of Array.from(fallbackStore.keys())) {
      if (k.startsWith(scopePrefix)) fallbackStore.delete(k)
    }
    const store = resolveBrowserStorage(params.localStorage)
    if (!store || typeof store.key !== 'function' || typeof store.length !== 'number') return
    try {
      const toDelete: string[] = []
      for (let i = 0; i < store.length; i += 1) {
        const k = store.key(i)
        if (k && k.startsWith(scopePrefix)) toDelete.push(k)
      }
      for (const k of toDelete) store.removeItem(k)
    } catch {
      // ignore storage errors
    }
  }

  // 云端写失败的变更：读到这些键时以本地为准并重推，避免恢复联网后云端旧值覆盖离线进度。
  const pendingKeys = new Map<string, { remove: true } | { value: unknown }>()
  const pendingClear = new Set<string>()

  const cloudOk = async (capability: string, payload: unknown): Promise<boolean> => {
    try {
      await params.requestCapability(capability, payload)
      return true
    } catch {
      return false
    }
  }

  /** 先补推待清空，再补推该键的待同步变更；返回云端是否已与本地一致。 */
  const syncPending = async (key?: string): Promise<boolean> => {
    const scope = getPrefix()
    if (pendingClear.has(scope)) {
      if (!(await cloudOk('storage.clear', { slug: params.slug }))) return false
      pendingClear.delete(scope)
    }
    if (key === undefined) return true
    const storageKey = fullKey(key)
    const op = pendingKeys.get(storageKey)
    if (!op) return true
    const ok =
      'remove' in op
        ? await cloudOk('storage.remove', { slug: params.slug, key })
        : await cloudOk('storage.set', { slug: params.slug, key, value: op.value })
    if (ok && pendingKeys.get(storageKey) === op) pendingKeys.delete(storageKey)
    return ok
  }

  return {
    async get<T = unknown>(key: string): Promise<T | null> {
      const storageKey = fullKey(key)
      if (shouldUseCloud() && (await syncPending(key))) {
        try {
          const remote = await params.requestCapability<{ value?: unknown } | unknown>('storage.get', {
            slug: params.slug,
            key,
          })
          const unwrapped =
            remote && typeof remote === 'object' && 'value' in (remote as Record<string, unknown>)
              ? (remote as { value?: unknown }).value
              : remote
          if (unwrapped !== undefined && unwrapped !== null) {
            try {
              writeLocalRaw(storageKey, JSON.stringify(unwrapped))
            } catch {
              // ignore non-serializable remote mirror failure
            }
            return unwrapped as T
          }
        } catch {
          // 宿主未授权或离线时回落本地缓存
        }
      }
      const raw = readLocalRaw(storageKey)
      if (raw === null) return null
      try {
        return JSON.parse(raw) as T
      } catch {
        return null
      }
    },

    async set(key: string, value: unknown): Promise<void> {
      const storageKey = fullKey(key)
      writeLocalRaw(storageKey, JSON.stringify(value))
      if (shouldUseCloud()) {
        // 云同步失败时保留本地/内存副本并记入待同步，不中断游戏主流程
        pendingKeys.set(storageKey, { value })
        await syncPending(key)
      }
    },

    async remove(key: string): Promise<void> {
      const storageKey = fullKey(key)
      removeLocalRaw(storageKey)
      if (shouldUseCloud()) {
        pendingKeys.set(storageKey, { remove: true })
        await syncPending(key)
      }
    },

    async clear(): Promise<void> {
      clearLocalScope()
      if (shouldUseCloud()) {
        const scope = getPrefix()
        for (const k of Array.from(pendingKeys.keys())) {
          if (k.startsWith(scope)) pendingKeys.delete(k)
        }
        pendingClear.add(scope)
        await syncPending()
      }
    },
  }
}
