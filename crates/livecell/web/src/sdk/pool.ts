import type { BaseClient, PooledClientHandle } from '#runtime/transport/client-types'

export interface PoolKeyParts {
  protocol: string
  url: string
  scope?: string
}

export interface ClientRegistryOptions {
  idleReleaseMs?: number
  setTimeout?: typeof globalThis.setTimeout
  clearTimeout?: typeof globalThis.clearTimeout
}

interface PoolEntry {
  key: string
  client: BaseClient
  refCount: number
  idleReleaseMs: number
  idleTimer: ReturnType<typeof globalThis.setTimeout> | null
}

export function buildPoolKey(parts: PoolKeyParts | string): string {
  if (typeof parts === 'string') return parts
  return `${parts.protocol}::${parts.url}::${parts.scope ?? 'default'}`
}

export class ClientRegistry {
  static readonly DEFAULT_IDLE_RELEASE_MS = 5000
  private readonly entries = new Map<string, PoolEntry>()
  private readonly defaultIdleReleaseMs: number
  private readonly setTimer: typeof globalThis.setTimeout
  private readonly clearTimer: typeof globalThis.clearTimeout
  private standaloneSeq = 0

  constructor(options: ClientRegistryOptions = {}) {
    this.defaultIdleReleaseMs = options.idleReleaseMs ?? ClientRegistry.DEFAULT_IDLE_RELEASE_MS
    this.setTimer = options.setTimeout ?? globalThis.setTimeout.bind(globalThis)
    this.clearTimer = options.clearTimeout ?? globalThis.clearTimeout.bind(globalThis)
  }

  acquire<T extends BaseClient>(keyParts: PoolKeyParts | string, factory: () => T, options?: { idleReleaseMs?: number }): PooledClientHandle<T> {
    const key = buildPoolKey(keyParts)
    let entry = this.entries.get(key)
    if (entry) {
      if (entry.idleTimer !== null) {
        this.clearTimer(entry.idleTimer)
        entry.idleTimer = null
      }
      entry.refCount += 1
    } else {
      entry = {
        key,
        client: factory(),
        refCount: 1,
        idleReleaseMs: options?.idleReleaseMs ?? this.defaultIdleReleaseMs,
        idleTimer: null,
      }
      this.entries.set(key, entry)
    }

    let released = false
    return {
      key,
      client: entry.client as T,
      pooled: true,
      release: () => {
        if (released) return
        released = true
        this.releaseEntry(key, entry!)
      },
    }
  }

  createStandalone<T extends BaseClient>(factory: () => T, keyHint?: PoolKeyParts | string): PooledClientHandle<T> {
    const client = factory()
    this.standaloneSeq += 1
    const baseKey = keyHint ? buildPoolKey(keyHint) : buildPoolKey({ protocol: client.protocol, url: client.url, scope: `standalone-${this.standaloneSeq}` })
    let released = false
    return {
      key: `${baseKey}#standalone-${this.standaloneSeq}`,
      client,
      pooled: false,
      release: () => {
        if (released) return
        released = true
        void client.close()
      },
    }
  }

  has(keyParts: PoolKeyParts | string): boolean {
    return this.entries.has(buildPoolKey(keyParts))
  }

  refCount(keyParts: PoolKeyParts | string): number {
    return this.entries.get(buildPoolKey(keyParts))?.refCount ?? 0
  }

  size(): number {
    return this.entries.size
  }

  closeAll(): void {
    for (const entry of this.entries.values()) {
      if (entry.idleTimer !== null) {
        this.clearTimer(entry.idleTimer)
        entry.idleTimer = null
      }
      void entry.client.close()
    }
    this.entries.clear()
  }

  private releaseEntry(key: string, entry: PoolEntry): void {
    if (this.entries.get(key) !== entry) return
    entry.refCount = Math.max(0, entry.refCount - 1)
    if (entry.refCount > 0) return

    const evict = () => {
      entry.idleTimer = null
      if (this.entries.get(key) !== entry || entry.refCount > 0) return
      this.entries.delete(key)
      void entry.client.close()
    }

    if (entry.idleReleaseMs <= 0) {
      evict()
      return
    }
    entry.idleTimer = this.setTimer(evict, entry.idleReleaseMs)
  }
}
