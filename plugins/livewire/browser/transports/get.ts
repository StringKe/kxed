import type { KxedCapabilities, RequestMode } from '../protocol'
import { HttpChannel } from './http'

const MODES = new Set<RequestMode>(['get', 'query', 'post', 'websocket'])

export class GetTransport {
  private cached: Promise<KxedCapabilities> | null = null

  constructor(private readonly channel: HttpChannel) {}

  capabilities(refresh = false) {
    if (refresh) this.cached = null
    if (!this.cached) this.cached = this.load()
    return this.cached.catch((error) => {
      this.cached = null
      throw error
    })
  }

  private async load(): Promise<KxedCapabilities> {
    const value = await this.channel.get()
    if (!value || typeof value !== 'object') throw new Error('Invalid Livewire capabilities')
    const capability = value as { protocol?: unknown; transport?: unknown }
    if (!Number.isSafeInteger(capability.protocol) || !Array.isArray(capability.transport) || !capability.transport.every((mode) => typeof mode === 'string' && MODES.has(mode as RequestMode))) throw new Error('Invalid Livewire capabilities')
    return { protocol: capability.protocol as number, transport: [...new Set(capability.transport as RequestMode[])] }
  }
}
