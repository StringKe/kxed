import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedRequests } from '../../src/client/requests.ts'

test('request facade keeps request modes, operations and mutation policy separate', async () => {
  const dispatched = []
  const requests = new KxedRequests({
    capabilities: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }),
    dispatch: async (request) => {
      dispatched.push(request)
      return { value: request.calls[0]?.method || request.updates[0]?.path, returns: [], revision: 4 }
    },
  })

  assert.deepEqual(await requests.get(), { protocol: 1, transport: ['get', 'query', 'post', 'websocket'] })
  await requests.query({ calls: [{ method: 'find', params: [142, { active: true }], metadata: { source: 'picker' } }] })
  await requests.post({ calls: [{ method: 'save' }] })
  await requests.websocket({ updates: [{ path: 'name', value: 'Alice' }] })
  await requests.call('publish', [7], { transport: 'websocket', metadata: { confirm: true } })
  await requests.update('status', 'active', { transport: 'post' })
  await requests.batch({ updates: [{ path: 'page', value: 2 }], calls: [{ method: 'refresh', params: [] }] })

  assert.deepEqual(
    dispatched.map(({ kind, transport, updates, calls }) => ({ kind, transport, updates, calls })),
    [
      { kind: 'query', transport: 'query', updates: [], calls: [{ method: 'find', params: [142, { active: true }], metadata: { source: 'picker' } }] },
      { kind: 'event', transport: 'post', updates: [], calls: [{ method: 'save', params: [], metadata: {} }] },
      { kind: 'event', transport: 'websocket', updates: [{ path: 'name', value: 'Alice' }], calls: [] },
      { kind: 'event', transport: 'websocket', updates: [], calls: [{ method: 'publish', params: [7], metadata: { confirm: true } }] },
      { kind: 'event', transport: 'post', updates: [{ path: 'status', value: 'active' }], calls: [] },
      { kind: 'event', transport: 'auto', updates: [{ path: 'page', value: 2 }], calls: [{ method: 'refresh', params: [], metadata: {} }] },
    ],
  )
  await assert.rejects(() => requests.batch({}), /must contain an update or call/)
})
