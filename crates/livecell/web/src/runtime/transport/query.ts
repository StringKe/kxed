import type { WireMessage } from '#runtime/protocol/index'
import type { HttpChannel } from './http'

export class QueryTransport {
  readonly #channel: HttpChannel
  readonly #active = new Map<string, AbortController>()

  constructor(channel: HttpChannel) {
    this.#channel = channel
  }

  async send(message: WireMessage) {
    if (message.kind !== 'query') throw new Error('QUERY transport requires a query command')
    const key = message.page + ':' + message.target
    this.#active.get(key)?.abort()
    const controller = new AbortController()
    this.#active.set(key, controller)
    try {
      return await this.#channel.send('QUERY', message, controller.signal)
    } finally {
      if (this.#active.get(key) === controller) this.#active.delete(key)
    }
  }

  stop() {
    for (const controller of this.#active.values()) controller.abort()
    this.#active.clear()
  }
}
