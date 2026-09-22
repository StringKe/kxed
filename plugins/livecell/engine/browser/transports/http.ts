import type { WireMessage } from '../protocol'

export class LivecellHttpError extends Error {
  constructor(readonly status: number) {
    super('Livecell HTTP ' + status)
    this.name = 'LivecellHttpError'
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
    if (!response.ok) throw new LivecellHttpError(response.status)
    return response.json() as Promise<unknown>
  }
}
