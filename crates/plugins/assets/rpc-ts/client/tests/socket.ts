export type Sent = Record<string, unknown>

/** 只实现传输用到的成员；事件由用例手动触发，用来控制收发时序。 */
export class FakeSocket {
  onopen: (() => void) | null = null
  onerror: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  onclose: ((event: { code: number; reason?: string; wasClean?: boolean }) => void) | null = null
  readonly sent: Sent[] = []
  closed: { code: number; reason?: string } | null = null

  constructor(
    readonly url: string,
    readonly protocols: string[],
  ) {}

  send(data: string) {
    this.sent.push(JSON.parse(data) as Sent)
  }

  open() {
    this.onopen?.()
  }

  receive(frame: Sent) {
    this.onmessage?.({ data: JSON.stringify(frame) })
  }

  fail() {
    this.onerror?.()
    this.onclose?.({ code: 1006 })
  }

  close(code = 1000, reason?: string) {
    this.closed = { code, reason }
    this.onclose?.({ code, reason, wasClean: code === 1000 })
  }
}

export function sockets() {
  const opened: FakeSocket[] = []
  const socket = (url: string, protocols: string[]) => {
    const ws = new FakeSocket(url, protocols)
    opened.push(ws)
    return ws as unknown as WebSocket
  }
  return { opened, socket }
}

export async function tick(ms = 0) {
  await new Promise((resolve) => setTimeout(resolve, ms))
}
