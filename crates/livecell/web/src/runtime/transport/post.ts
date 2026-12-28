import type { WireMessage } from '#runtime/protocol/index'
import type { HttpChannel } from './http'

export class PostTransport {
  readonly #channel: HttpChannel
  readonly #active = new Map<string, Set<AbortController>>()

  constructor(channel: HttpChannel) {
    this.#channel = channel
  }

  #abort(eventId: string) {
    for (const controller of this.#active.get(eventId) ?? []) controller.abort()
  }

  #settle(eventId: string, winner: AbortController) {
    for (const controller of this.#active.get(eventId) ?? []) if (controller !== winner) controller.abort()
  }

  async send(message: WireMessage) {
    if (message.kind === 'query' || message.kind === 'connect') throw new Error('POST transport cannot send ' + message.kind + ' commands')
    const controller = new AbortController()
    let attempts = this.#active.get(message.event_id)
    if (!attempts) {
      attempts = new Set()
      this.#active.set(message.event_id, attempts)
    }
    attempts.add(controller)
    try {
      const response = await this.#channel.send('POST', message, controller.signal)
      this.#settle(message.event_id, controller)
      return response
    } finally {
      const current = this.#active.get(message.event_id)
      current?.delete(controller)
      if (current?.size === 0) this.#active.delete(message.event_id)
    }
  }

  replay(message: WireMessage) {
    this.#abort(message.event_id)
    return this.send(message)
  }

  cancel(eventId: string) {
    this.#abort(eventId)
    this.#active.delete(eventId)
  }

  stop() {
    for (const attempts of this.#active.values()) for (const controller of attempts) controller.abort()
    this.#active.clear()
  }
}
