import type { WireMessage } from '../protocol'

export class LivewireHttpError extends Error {
  constructor(readonly status: number) {
    super('Livewire HTTP ' + status)
    this.name = 'LivewireHttpError'
  }
}

export class HttpChannel {
  constructor(private readonly endpoint: () => string) {}

  get() {
    return this.request({ method: 'GET', credentials: 'same-origin' })
  }

  async send(method: 'POST' | 'QUERY', message: WireMessage, signal?: AbortSignal) {
    return this.request({ method, credentials: 'same-origin', headers: { 'content-type': 'application/json', 'x-csrf-token': message.csrf }, body: JSON.stringify(message), signal })
  }

  private async request(init: RequestInit) {
    const response = await fetch(this.endpoint(), init)
    if (!response.ok) throw new LivewireHttpError(response.status)
    return response.json() as Promise<unknown>
  }
}
