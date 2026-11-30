import assert from 'node:assert/strict'
import type { IncomingMessage, ServerResponse } from 'node:http'
import { describe, test } from 'vite-plus/test'
import { buildProxyConfig, createReadinessMiddleware, matchesProxyPrefix } from '../src/proxy.ts'
import { SHORT_WAIT_MS } from './limits.ts'

describe('proxy config and readiness middleware', () => {
  test('buildProxyConfig generates same-origin WS proxy and respects user overrides', () => {
    const proxy = buildProxyConfig(
      'http://127.0.0.1:18080',
      {
        prefixes: ['/_rpc', '/api'],
        timeout: 0,
        extra: { '/openapi.json': { target: 'http://127.0.0.1:18080', changeOrigin: false } },
      },
      {
        '/api': { target: 'http://127.0.0.1:9999', changeOrigin: true },
      },
    )

    const rpcEntry = proxy['/_rpc']
    assert.equal(typeof rpcEntry, 'object')
    if (typeof rpcEntry === 'object') {
      assert.equal(rpcEntry.target, 'http://127.0.0.1:18080')
      assert.equal(rpcEntry.ws, true)
      assert.equal(rpcEntry.changeOrigin, false)
      assert.equal(rpcEntry.timeout, 0)
      assert.equal(rpcEntry.proxyTimeout, 0)
    }

    const apiEntry = proxy['/api']
    assert.equal(typeof apiEntry, 'object')
    if (typeof apiEntry === 'object') {
      assert.equal(apiEntry.target, 'http://127.0.0.1:9999')
    }

    assert.ok('/openapi.json' in proxy)
  })

  test('matchesProxyPrefix matches exact and nested paths without false positives', () => {
    assert.equal(matchesProxyPrefix('/_rpc', ['/_rpc']), true)
    assert.equal(matchesProxyPrefix('/_rpc/orders.create?x=1', ['/_rpc']), true)
    assert.equal(matchesProxyPrefix('/_rpc_extra/foo', ['/_rpc']), false)
    assert.equal(matchesProxyPrefix('/index.html', ['/_rpc']), false)
    assert.equal(matchesProxyPrefix(undefined, ['/_rpc']), false)
  })

  test('readiness middleware queues matching requests and returns 503 with Retry-After on timeout', async () => {
    let ready = false
    let release!: (ok: boolean) => void
    const mw = createReadinessMiddleware({
      prefixes: ['/_rpc'],
      isReady: () => ready,
      waitForReady: () =>
        new Promise<boolean>((resolve) => {
          release = resolve
        }),
      readyTimeout: SHORT_WAIT_MS,
    })

    // 非代理路径直接放行。
    let nonProxyNext = false
    mw({ url: '/src/main.ts', destroyed: false } as IncomingMessage, {} as ServerResponse, () => {
      nonProxyNext = true
    })
    assert.equal(nonProxyNext, true)

    // 未就绪的代理路径排队，就绪后放行。
    let queuedNext = false
    mw({ url: '/_rpc/ping', destroyed: false } as IncomingMessage, { writableEnded: false } as ServerResponse, () => {
      queuedNext = true
    })
    assert.equal(queuedNext, false)
    ready = true
    release(true)
    await Promise.resolve()
    assert.equal(queuedNext, true)

    // 超时后返回 503 并带 Retry-After。
    ready = false
    const headers = new Map<string, string>()
    let endedBody = ''
    const resState = {
      writableEnded: false,
      statusCode: 200,
      setHeader(name: string, value: string) {
        headers.set(name, value)
      },
      end(body: string) {
        endedBody = body
        resState.writableEnded = true
      },
    }
    const fakeRes = resState as unknown as ServerResponse

    mw({ url: '/_rpc/ping', destroyed: false } as IncomingMessage, fakeRes, () => {
      assert.fail('timed out request must not call next')
    })
    release(false)
    await Promise.resolve()
    assert.equal(fakeRes.statusCode, 503)
    assert.equal(headers.get('Retry-After'), '1')
    assert.ok(endedBody.includes('backend_not_ready'))
  })
})
