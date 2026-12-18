import assert from 'node:assert/strict'
import { runInNewContext } from 'node:vm'

const base = process.argv[2]
const bundle = await fetch(base + '/_rpc/_client.js')
assert.equal(bundle.status, 200)
const script = await bundle.text()
const deadline = setTimeout(() => { throw new Error('reconnect timed out') }, 15000)

for (const mode of ['sse', 'ws']) {
  const window = { $kxed: { base } }
  const id = 'client-' + mode
  const cursors = []
  let connections = 0
  let disconnect
  class Socket extends WebSocket {
    constructor(url, protocols) {
      if (++connections === 2) throw new Error('simulated handshake failure')
      super(url, protocols)
      disconnect = () => new Promise(resolve => {
        this.addEventListener('close', resolve, { once: true })
        this.close()
      })
    }
    send(data) {
      const { kind, resume_from, resume_epoch } = JSON.parse(data)
      if (kind === 'call' && resume_from !== undefined) cursors.push(`${resume_epoch}:${resume_from}`)
      super.send(data)
    }
  }
  const send = (url, init) => {
    assert.equal(mode, 'sse', 'WebSocket must not fall back after connecting')
    const stop = new AbortController()
    disconnect = () => stop.abort()
    const cursor = new Headers(init.headers).get('last-event-id')
    if (cursor) cursors.push(cursor)
    return fetch(url, { ...init, signal: stop.signal })
  }
  runInNewContext(script, {
    window, document: new EventTarget(), TextDecoder, setTimeout, clearTimeout, fetch: send,
    WebSocket: mode === 'ws' ? Socket : class { constructor() { throw new Error('HTTP only') } },
  })
  const stream = window.$kxed.rpc.rp_it.room({ id, ready: true })[Symbol.asyncIterator]()
  const take = async () => (await stream.next()).value.text
  const publish = async text => {
    const response = await fetch(base + '/_rpc/rp_it.say_in', {
      method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ id, text }),
    })
    assert.equal(response.status, 200)
  }
  assert.equal(await take(), 'ready')
  for (const [index, text] of ['首条', '重连🍵', '再次重连'].entries()) {
    await publish(text)
    assert.equal(await take(), text)
    if (index > 0) assert.equal(await take(), 'ready')
    await disconnect()
  }
  assert.equal(cursors.length, 2)
  if (mode === 'ws') assert.equal(connections, 4)
  assert.match(cursors[0], /^[a-zA-Z0-9_-]{1,64}:1$/)
  assert.equal(cursors[1], cursors[0].replace(/:1$/, ':2'))
  console.log(mode, cursors, '首条 → 重连🍵 → 再次重连')
  await stream.return()
}
clearTimeout(deadline)
