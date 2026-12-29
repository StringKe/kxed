import { expect, it } from 'vite-plus/test'
import { KxedRequests } from '../requests'

it('请求门面分开处理请求模式、操作与变更策略', async () => {
  const dispatched = []
  const requests = new KxedRequests({
    capabilities: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }),
    dispatch: async (request) => {
      dispatched.push(request)
      return { value: request.calls[0]?.method || request.updates[0]?.path, returns: [], revision: 4 }
    },
  })

  expect(await requests.get()).toStrictEqual({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] })
  await requests.query({ calls: [{ method: 'find', params: [142, { active: true }], metadata: { source: 'picker' } }] })
  await requests.post({ calls: [{ method: 'save' }] })
  await requests.websocket({ updates: [{ path: 'name', value: 'Alice' }] })
  await requests.call('publish', [7], { transport: 'websocket', metadata: { confirm: true } })
  await requests.update('status', 'active', { transport: 'post' })
  await requests.batch({ updates: [{ path: 'page', value: 2 }], calls: [{ method: 'refresh', params: [] }] })

  expect(dispatched.map(({ kind, transport, updates, calls }) => ({ kind, transport, updates, calls }))).toStrictEqual([
    { kind: 'query', transport: 'query', updates: [], calls: [{ method: 'find', params: [142, { active: true }], metadata: { source: 'picker' } }] },
    { kind: 'event', transport: 'post', updates: [], calls: [{ method: 'save', params: [], metadata: {} }] },
    { kind: 'event', transport: 'websocket', updates: [{ path: 'name', value: 'Alice' }], calls: [] },
    { kind: 'event', transport: 'websocket', updates: [], calls: [{ method: 'publish', params: [7], metadata: { confirm: true } }] },
    { kind: 'event', transport: 'post', updates: [{ path: 'status', value: 'active' }], calls: [] },
    { kind: 'event', transport: 'auto', updates: [{ path: 'page', value: 2 }], calls: [{ method: 'refresh', params: [], metadata: {} }] },
  ])
  await expect(() => requests.batch({})).rejects.toThrow(/must contain an update or call/)
})
