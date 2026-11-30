import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import path from 'node:path'
import { createServer, type ViteDevServer } from 'vite'
import { describe, test } from 'vite-plus/test'
import { kxed } from '../dist/kxed-vite.ts'
import { EVENT_LIMIT_MS, SHUTDOWN_TIMEOUT_MS } from '../test/limits.ts'
import { createTempWorkspace, extractCookieHeader, extractPort, isPortFree, isProcessAlive, openWs, pollUntil, readAddrInfo, requireWebSpaBin } from './support.ts'

describe('vite-plugin real process dev lifecycle (T1, T3, T4, T9)', () => {
  test('cold start zero-502, same-origin cookie + WS subscription + cross-origin 403, config reload restart, and clean shutdown', async () => {
    const bin = requireWebSpaBin()
    const ws = await createTempWorkspace()
    let server: ViteDevServer | null = null

    try {
      server = await createServer({
        configFile: false,
        root: ws.webDir,
        logLevel: 'silent',
        server: { host: '127.0.0.1', port: 0, strictPort: false },
        plugins: [
          kxed({
            backend: {
              cwd: ws.root,
              bin,
              addrFile: ws.addrFile,
              watch: [],
              watchConfig: ['config'],
              readyTimeout: EVENT_LIMIT_MS,
              shutdownTimeout: SHUTDOWN_TIMEOUT_MS,
            },
            proxy: { prefixes: ['/_rpc', '/api'] },
            types: { out: ws.typesOut },
          }),
        ],
      })
      await server.listen()
      const vitePort = extractPort(server.httpServer)
      const viteOrigin = `http://127.0.0.1:${vitePort}`

      // T1：冷启动期间发起请求应排队至 200，不得返回 502。
      const coldRes = await fetch(`${viteOrigin}/_rpc/board.status`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Origin: viteOrigin },
        body: '{}',
      })
      assert.notEqual(coldRes.status, 502)
      assert.equal(coldRes.status, 200)
      const coldBody = (await coldRes.json()) as { session: { authenticated: boolean }; tasks: unknown[] }
      assert.equal(coldBody.session.authenticated, false)
      assert.ok(Array.isArray(coldBody.tasks))

      const initialAddr = await pollUntil(() => readAddrInfo(ws.addrFile), EVENT_LIMIT_MS, 'initial addr_file')
      const backendPort = Number(initialAddr.http.split(':').pop())
      assert.ok(Number.isInteger(backendPort) && backendPort > 0)

      // T3：同源 Cookie 登录 + /_rpc/ws 101 实时订阅 + 直连后端非法 Origin 403。
      const loginRes = await fetch(`${viteOrigin}/api/login`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Origin: viteOrigin },
        body: JSON.stringify({ username: 'alice' }),
      })
      assert.equal(loginRes.status, 200)
      const cookie = extractCookieHeader(loginRes)
      assert.ok(cookie.length > 0, '登录应返回 Set-Cookie')

      const authedRes = await fetch(`${viteOrigin}/_rpc/board.status`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Origin: viteOrigin, Cookie: cookie },
        body: '{}',
      })
      assert.equal(authedRes.status, 200)
      const authedBody = (await authedRes.json()) as { session: { authenticated: boolean; username: string | null } }
      assert.equal(authedBody.session.authenticated, true)
      assert.equal(authedBody.session.username, 'alice')

      const conn = await openWs({
        host: '127.0.0.1',
        port: vitePort,
        path: '/_rpc/ws',
        origin: viteOrigin,
        cookie,
        protocol: 'kxed-rpc',
      })
      try {
        assert.equal(conn.statusCode, 101)
        conn.sendText(JSON.stringify({ corr: 1, kind: 'call', name: 'board.events', input: {} }))

        const eventPromise = conn.readText(EVENT_LIMIT_MS)
        const createRes = await fetch(`${viteOrigin}/_rpc/board.create`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', Origin: viteOrigin, Cookie: cookie },
          body: JSON.stringify({ title: 'e2e-realtime-task' }),
        })
        assert.equal(createRes.status, 200)

        const rawFrame = await eventPromise
        const frame = JSON.parse(rawFrame) as { corr: number; kind: string; payload?: { task?: { title?: string } } }
        assert.equal(frame.corr, 1)
        assert.equal(frame.kind, 'item')
        assert.equal(frame.payload?.task?.title, 'e2e-realtime-task')
      } finally {
        conn.close()
      }

      const evilWs = await openWs({
        host: '127.0.0.1',
        port: backendPort,
        path: '/_rpc/ws',
        origin: 'http://evil.test',
        protocol: 'kxed-rpc',
      })
      evilWs.close()
      assert.equal(evilWs.statusCode, 403)

      // T4：修改配置触发重启，新 pid 写入 addr_file，旧进程在 shutdownTimeout 内退出，Vite 端口不变，排队请求成功。
      const oldPid = initialAddr.pid
      await fs.writeFile(path.join(ws.configDir, 'reload.toml'), '# trigger-restart\n', 'utf8')

      const newAddr = await pollUntil(
        async () => {
          const info = await readAddrInfo(ws.addrFile)
          return info && info.pid !== oldPid ? info : null
        },
        EVENT_LIMIT_MS,
        'restarted backend pid',
      )
      assert.notEqual(newAddr.pid, oldPid)
      assert.equal(extractPort(server.httpServer), vitePort)

      await pollUntil(() => (!isProcessAlive(oldPid) ? true : null), SHUTDOWN_TIMEOUT_MS, 'old backend exit')

      const afterRestartRes = await fetch(`${viteOrigin}/_rpc/board.status`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Origin: viteOrigin },
        body: '{}',
      })
      assert.notEqual(afterRestartRes.status, 502)
      assert.equal(afterRestartRes.status, 200)

      // T9：关闭 Vite 后后端进程干净回收，端口释放无孤儿。
      const finalPid = newAddr.pid
      const finalPort = Number(newAddr.http.split(':').pop())
      await server.close()
      server = null

      await pollUntil(() => (!isProcessAlive(finalPid) ? true : null), SHUTDOWN_TIMEOUT_MS, 'backend process shutdown')
      await pollUntil(async () => ((await isPortFree(finalPort)) ? true : null), SHUTDOWN_TIMEOUT_MS, 'backend port release')
    } finally {
      if (server) await server.close()
      await ws.cleanup()
    }
  })
})
