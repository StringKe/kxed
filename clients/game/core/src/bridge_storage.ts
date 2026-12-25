import type { Accessor } from 'solid-js'
import type { SubAppTransportMode } from '@kxed/solid'
import type { GamePlayerInfo, GameStorageAdapter, GameStorageLike, GameStorageLoadResult } from './bridge_types.js'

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

/** 宿主没有抛错、但用 `{ ok: false }` 报告失败。 */
function isRefused(reply: unknown): boolean {
  return !!reply && typeof reply === 'object' && 'ok' in reply && reply.ok === false
}

/** 宿主没有开放存储能力（403）时只用本地存储，不算云端故障。 */
function isNotGranted(error: unknown): boolean {
  return !!error && typeof error === 'object' && 'status' in error && error.status === 403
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

  const clearLocalPrefix = (scopePrefix: string): void => {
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

  const readLocal = <T>(k: string): T | null => {
    const raw = readLocalRaw(k)
    if (raw === null) return null
    try {
      return JSON.parse(raw) as T
    } catch {
      return null
    }
  }

  const localResult = <T>(k: string): GameStorageLoadResult<T> => {
    const value = readLocal<T>(k)
    return value === null ? { status: 'missing' } : { status: 'found', value }
  }

  // 本地副本与云端一致的标记，随本地副本一起持久化。云端没有这个键时据此区分「别处删掉了」和「本地进度从没传上去」。
  const syncedKey = (k: string) => `${prefix}:synced${k.slice(prefix.length)}`

  // 云端写失败的变更：读到这些键时以本地为准并重推，避免恢复联网后云端旧值覆盖离线进度。
  const pendingKeys = new Map<string, { remove: true } | { value: unknown }>()
  const pendingClear = new Set<string>()
  // 云端读失败的键：游戏没见过云端的值，重新读到之前不推送，否则会盖掉云端的新进度。
  const unreadKeys = new Set<string>()

  const cloudWrite = async (capability: string, payload: unknown): Promise<'synced' | 'local-only' | 'failed'> => {
    try {
      return isRefused(await params.requestCapability(capability, payload)) ? 'failed' : 'synced'
    } catch (error) {
      return isNotGranted(error) ? 'local-only' : 'failed'
    }
  }

  /** 先补推待清空，再补推该键的待同步变更；返回是否已没有待同步内容。 */
  const syncPending = async (key?: string): Promise<boolean> => {
    const scope = getPrefix()
    if (pendingClear.has(scope)) {
      if ((await cloudWrite('storage.clear', { slug: params.slug })) === 'failed') return false
      pendingClear.delete(scope)
    }
    if (key === undefined) return true
    const storageKey = `${scope}${key}`
    const op = pendingKeys.get(storageKey)
    if (!op) return true
    if (unreadKeys.has(storageKey)) return false
    const result =
      'remove' in op
        ? await cloudWrite('storage.remove', { slug: params.slug, key })
        : await cloudWrite('storage.set', { slug: params.slug, key, value: op.value })
    if (result === 'failed') return false
    if (pendingKeys.get(storageKey) === op) {
      pendingKeys.delete(storageKey)
      if (result === 'synced' && 'value' in op) writeLocalRaw(syncedKey(storageKey), '1')
    }
    return true
  }

  const load = async <T = unknown>(key: string): Promise<GameStorageLoadResult<T>> => {
    const storageKey = fullKey(key)
    if (!shouldUseCloud()) return localResult<T>(storageKey)
    const unread = unreadKeys.has(storageKey)
    if (!unread && !(await syncPending(key))) return localResult<T>(storageKey)

    let remote: unknown
    try {
      remote = await params.requestCapability('storage.get', { slug: params.slug, key })
      if (isRefused(remote)) throw new Error('storage.get refused by host')
    } catch (error) {
      if (isNotGranted(error)) {
        unreadKeys.delete(storageKey)
        return localResult<T>(storageKey)
      }
      unreadKeys.add(storageKey)
      return { status: 'unavailable', local: readLocal<T>(storageKey) }
    }
    unreadKeys.delete(storageKey)

    const value = remote && typeof remote === 'object' && 'value' in remote ? remote.value : remote
    if (value !== undefined && value !== null) {
      if (unread) pendingKeys.delete(storageKey)
      try {
        writeLocalRaw(storageKey, JSON.stringify(value))
        writeLocalRaw(syncedKey(storageKey), '1')
      } catch {
        // ignore non-serializable remote mirror failure
      }
      return { status: 'found', value: value as T }
    }

    if (readLocalRaw(syncedKey(storageKey)) !== null) {
      removeLocalRaw(storageKey)
      removeLocalRaw(syncedKey(storageKey))
      return { status: 'missing' }
    }
    const local = localResult<T>(storageKey)
    if (local.status === 'found') {
      pendingKeys.set(storageKey, { value: local.value })
      await syncPending(key)
    }
    return local
  }

  return {
    load,

    async get<T = unknown>(key: string): Promise<T | null> {
      const result = await load<T>(key)
      if (result.status === 'found') return result.value
      return result.status === 'unavailable' ? result.local : null
    },

    async set(key: string, value: unknown): Promise<boolean> {
      const storageKey = fullKey(key)
      writeLocalRaw(storageKey, JSON.stringify(value))
      removeLocalRaw(syncedKey(storageKey))
      if (!shouldUseCloud()) return true
      // 云同步失败时保留本地/内存副本并记入待同步，不中断游戏主流程
      pendingKeys.set(storageKey, { value })
      return syncPending(key)
    },

    async remove(key: string): Promise<boolean> {
      const storageKey = fullKey(key)
      removeLocalRaw(storageKey)
      removeLocalRaw(syncedKey(storageKey))
      if (!shouldUseCloud()) return true
      pendingKeys.set(storageKey, { remove: true })
      return syncPending(key)
    },

    async clear(): Promise<boolean> {
      const scope = getPrefix()
      clearLocalPrefix(scope)
      clearLocalPrefix(syncedKey(scope))
      if (!shouldUseCloud()) return true
      for (const k of Array.from(pendingKeys.keys())) {
        if (k.startsWith(scope)) pendingKeys.delete(k)
      }
      for (const k of Array.from(unreadKeys)) {
        if (k.startsWith(scope)) unreadKeys.delete(k)
      }
      pendingClear.add(scope)
      return syncPending()
    },

    async flush(): Promise<boolean> {
      if (!shouldUseCloud()) return true
      const scope = getPrefix()
      let synced = await syncPending()
      for (const k of Array.from(pendingKeys.keys())) {
        // 补推途中切换账号时停下，剩余内容留给原账号，不写进新账号的云端。
        if (getPrefix() !== scope) return false
        if (k.startsWith(scope)) synced = (await syncPending(k.slice(scope.length))) && synced
      }
      return synced
    },
  }
}
