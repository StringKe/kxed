import type { Frame } from '../src/runtime.ts'

type Sent = { url: string; init: RequestInit }

export function sse(frames: Frame[], options: { kind?: string; cut?: boolean } = {}): Response {
  return rawSse(
    frames.map((frame) => `event: ${frame.kind}\ndata: ${JSON.stringify(frame)}\n\n`),
    options.cut,
    options.kind,
  )
}

export function rawSse(chunks: (string | Uint8Array)[], cut = false, kind?: string): Response {
  const encoder = new TextEncoder()
  const pending = [...chunks]
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      const next = pending.shift()
      if (next !== undefined) controller.enqueue(typeof next === 'string' ? encoder.encode(next) : next)
      else if (cut) controller.error(new TypeError('network error'))
      else controller.close()
    },
  })
  const headers: Record<string, string> = { 'content-type': 'text/event-stream' }
  if (kind) headers['x-kxed-kind'] = kind
  return new Response(body, { headers })
}

export function json(value: unknown, status = 200): Response {
  return new Response(JSON.stringify(value), { status, headers: { 'content-type': 'application/json' } })
}

export function server(replies: (() => Response)[]) {
  const sent: Sent[] = []
  const fetch = (async (url: string, init: RequestInit) => {
    sent.push({ url, init })
    const reply = replies.shift()
    if (!reply) throw new TypeError('no more replies')
    return reply()
  }) as unknown as typeof globalThis.fetch
  return { sent, fetch }
}

export const jsonInputs = [undefined, null, false, 0, '', '示例'].flatMap((value): [unknown, unknown][] => [
  [value, value],
  [[value], [value === undefined ? null : value]],
  [{ value }, value === undefined ? {} : { value }],
])

export const fast = { baseMs: 1, maxMs: 2 }

export async function collect(iterable: AsyncIterable<unknown>): Promise<unknown[]> {
  const items: unknown[] = []
  for await (const item of iterable) items.push(item)
  return items
}
