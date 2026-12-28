import { isPooledHandle } from '#runtime/transport/client-types'
import type { BaseClient, BidirectionalClient, CommandRequestOptions, CommandTransportClient, DatagramClient, PooledClientHandle, PushStreamClient, Unsubscribe } from '#runtime/transport/client-types'

export type ClientSlot<T extends BaseClient = BaseClient> = T | PooledClientHandle<T>

export interface ComposedClientOptions {
  command?: ClientSlot<CommandTransportClient | BidirectionalClient>
  push?: ClientSlot<PushStreamClient>
  realtime?: ClientSlot<BidirectionalClient | DatagramClient | BaseClient>
  extras?: Record<string, ClientSlot<BaseClient>>
}

interface SlotRecord {
  client: BaseClient
  handle: PooledClientHandle | null
}

function toSlotRecord(slot?: ClientSlot<BaseClient>): SlotRecord | null {
  if (!slot) return null
  if (isPooledHandle(slot)) return { client: slot.client, handle: slot }
  return { client: slot, handle: null }
}

export class ComposedClient {
  private readonly slots = new Map<string, SlotRecord>()
  private readonly pushListeners = new Set<(message: unknown) => void>()
  private readonly pushErrorListeners = new Set<(error: unknown) => void>()
  private unsubPushMessage: Unsubscribe | null = null
  private unsubPushError: Unsubscribe | null = null
  private closed = false

  constructor(options: ComposedClientOptions = {}) {
    if (options.command) this.setSlot('command', options.command)
    if (options.push) this.setSlot('push', options.push)
    if (options.realtime) this.setSlot('realtime', options.realtime)
    if (options.extras) {
      for (const [name, slot] of Object.entries(options.extras)) this.setSlot(name, slot)
    }
  }

  get command(): (CommandTransportClient | BidirectionalClient) | undefined {
    return this.slots.get('command')?.client as (CommandTransportClient | BidirectionalClient) | undefined
  }

  get push(): PushStreamClient | undefined {
    return this.slots.get('push')?.client as PushStreamClient | undefined
  }

  get realtime(): (BidirectionalClient | DatagramClient | BaseClient) | undefined {
    return this.slots.get('realtime')?.client as (BidirectionalClient | DatagramClient | BaseClient) | undefined
  }

  slot<T extends BaseClient = BaseClient>(name: string): T | undefined {
    return this.slots.get(name)?.client as T | undefined
  }

  protocols(): Record<string, string> {
    const out: Record<string, string> = {}
    for (const [name, record] of this.slots.entries()) out[name] = record.client.protocol
    return out
  }

  async send<TReq = unknown, TRes = unknown>(payload: TReq, options?: CommandRequestOptions): Promise<TRes> {
    const target = this.command
    if (!target) throw new Error('ComposedClient has no command client configured')
    const result = await (target as CommandTransportClient).send<TReq, TRes>(payload, options)
    return result
  }

  onPush<T = unknown>(listener: (message: T) => void): Unsubscribe {
    const wrapped = listener as (message: unknown) => void
    this.pushListeners.add(wrapped)
    return () => {
      this.pushListeners.delete(wrapped)
    }
  }

  onPushError(listener: (error: unknown) => void): Unsubscribe {
    this.pushErrorListeners.add(listener)
    return () => {
      this.pushErrorListeners.delete(listener)
    }
  }

  setCommand(next?: ClientSlot<CommandTransportClient | BidirectionalClient>): void {
    this.setSlot('command', next)
  }

  setPush(next?: ClientSlot<PushStreamClient>): void {
    this.setSlot('push', next)
  }

  setRealtime(next?: ClientSlot<BidirectionalClient | DatagramClient | BaseClient>): void {
    this.setSlot('realtime', next)
  }

  setSlot(name: string, next?: ClientSlot<BaseClient>): void {
    if (this.closed) throw new Error('ComposedClient is closed')
    const previous = this.slots.get(name) ?? null
    const incoming = toSlotRecord(next)

    if (name === 'push') this.detachPushListeners()
    if (incoming) this.slots.set(name, incoming)
    else this.slots.delete(name)
    if (name === 'push' && incoming) this.attachPushListeners(incoming.client as PushStreamClient)

    if (previous) this.releaseIfUnused(previous)
  }

  close(): void {
    if (this.closed) return
    this.closed = true
    this.detachPushListeners()
    const snapshot = [...this.slots.values()]
    this.slots.clear()
    const closedHandles = new Set<PooledClientHandle>()
    const closedClients = new Set<BaseClient>()
    for (const record of snapshot) {
      if (record.handle) {
        if (!closedHandles.has(record.handle)) {
          closedHandles.add(record.handle)
          record.handle.release()
        }
      } else if (!closedClients.has(record.client)) {
        closedClients.add(record.client)
        void record.client.close()
      }
    }
  }

  private attachPushListeners(client: PushStreamClient): void {
    this.unsubPushMessage = client.onMessage((message) => {
      for (const listener of this.pushListeners) listener(message)
    })
    if (typeof client.onError === 'function') {
      this.unsubPushError = client.onError((error) => {
        for (const listener of this.pushErrorListeners) listener(error)
      })
    }
  }

  private detachPushListeners(): void {
    this.unsubPushMessage?.()
    this.unsubPushMessage = null
    this.unsubPushError?.()
    this.unsubPushError = null
  }

  private releaseIfUnused(record: SlotRecord): void {
    if (record.handle) {
      for (const active of this.slots.values()) {
        if (active.handle === record.handle) return
      }
      record.handle.release()
      return
    }
    for (const active of this.slots.values()) {
      if (active.client === record.client) return
    }
    void record.client.close()
  }
}

export function composeClient(options: ComposedClientOptions = {}): ComposedClient {
  return new ComposedClient(options)
}
