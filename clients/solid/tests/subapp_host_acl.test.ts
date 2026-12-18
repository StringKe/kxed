import { describe, expect, it, vi } from 'vitest'
import { createSubAppHost, type SubAppHostOptions, type SubAppMessagePortLike } from '../src/index.js'

type Reply = { type: string; callId: string; status?: number; error?: { error?: string }; frame?: { kind: string; payload?: { status?: number; error?: string } } }

// 直接以子应用身份向宿主端口发原始消息，覆盖不经 bridge 封装的恶意调用。
function hostWithRawPort(overrides: Partial<SubAppHostOptions> = {}) {
  const executeSubRpc = vi.fn(async (name: string, input: unknown, options: { headers?: Record<string, string> }) => ({
    name,
    input,
    headers: options.headers,
  }))
  const onConfirmCapability = vi.fn(async () => false)
  let listener: ((event: { data: unknown }) => void) | undefined
  const waiting = new Map<string, (reply: Reply) => void>()
  const port: SubAppMessagePortLike = {
    postMessage(message) {
      const reply = message as Reply
      waiting.get(reply.callId)?.(reply)
      waiting.delete(reply.callId)
    },
    addEventListener(_type, fn) {
      listener = fn
    },
  }
  const host = createSubAppHost({
    appId: 'mini-app',
    sandboxOrigin: 'https://mini-app.sandbox.example.com',
    hostOrigin: 'https://app.example.com',
    permissions: ['storage.*', 'payment.request', 'profile.read'],
    executeSubRpc,
    onConfirmCapability,
    ...overrides,
  })
  host.attachPort(port)
  let seq = 0
  const send = (msg: Record<string, unknown>) => {
    const callId = `c${++seq}`
    const reply = new Promise<Reply>((resolve) => waiting.set(callId, resolve))
    listener?.({ data: { channel: 'kxed_sub_rpc', callId, ...msg } })
    return reply
  }
  return { host, send, executeSubRpc, onConfirmCapability }
}

describe('SubApp host 能力入口统一鉴权', () => {
  it('高危能力改走 call 或 stream 消息时同样要求用户确认，拒绝后不执行', async () => {
    const { send, executeSubRpc, onConfirmCapability } = hostWithRawPort()

    const call = await send({ type: 'call', name: 'payment.request', input: { amount: 50 } })
    expect(call).toMatchObject({ type: 'reject', status: 403, error: { error: 'subapp_user_denied' } })

    const stream = await send({ type: 'stream', name: 'payment.request', input: { amount: 50 } })
    expect(stream).toMatchObject({ type: 'frame', frame: { kind: 'error', payload: { status: 403, error: 'subapp_user_denied' } } })

    expect(onConfirmCapability).toHaveBeenCalledTimes(2)
    expect(onConfirmCapability).toHaveBeenCalledWith('payment.request', { amount: 50 })
    expect(executeSubRpc).not.toHaveBeenCalled()
  })

  it('用户确认后 call 消息才执行高危能力', async () => {
    const { send, executeSubRpc } = hostWithRawPort({ onConfirmCapability: async () => true })

    const call = await send({ type: 'call', name: 'payment.request', input: { amount: 50 } })
    expect(call).toMatchObject({ type: 'resolve' })
    expect(executeSubRpc).toHaveBeenCalledWith('payment.request', { amount: 50 }, expect.anything())
  })

  it('前缀规则拒绝路径穿越与非法字符的名字', async () => {
    const { send, executeSubRpc } = hostWithRawPort()
    const names = ['storage./../account.delete', 'storage.%2e%2e/account.delete', 'storage..x', 'storage.', 'storage.a/b']

    for (const name of names) {
      expect(await send({ type: 'call', name })).toMatchObject({ status: 403, error: { error: 'subapp_permission_denied' } })
      expect(await send({ type: 'stream', name })).toMatchObject({
        frame: { kind: 'error', payload: { status: 403, error: 'subapp_permission_denied' } },
      })
      expect(await send({ type: 'capability', capability: name })).toMatchObject({
        status: 403,
        error: { error: 'subapp_permission_denied' },
      })
    }
    expect(await send({ type: 'capability', capability: { toString: () => 'profile.read' } })).toMatchObject({
      status: 403,
      error: { error: 'subapp_permission_denied' },
    })
    expect(executeSubRpc).not.toHaveBeenCalled()

    expect(await send({ type: 'call', name: 'storage.get-item' })).toMatchObject({ type: 'resolve' })
  })

  it('只向宿主执行器透传 idempotency-key，丢弃子应用自填的其他请求头', async () => {
    const { send, executeSubRpc } = hostWithRawPort()
    const headers = { 'Idempotency-Key': 'k1', 'x-password-confirmation': 'secret', cookie: 'sid=1' }

    await send({ type: 'call', name: 'profile.read', headers })
    await send({ type: 'stream', name: 'profile.read', headers: { 'x-password-confirmation': 'secret' } })

    expect(executeSubRpc.mock.calls[0]?.[2].headers).toEqual({ 'idempotency-key': 'k1' })
    expect(executeSubRpc.mock.calls[1]?.[2].headers).toBeUndefined()
  })
})
