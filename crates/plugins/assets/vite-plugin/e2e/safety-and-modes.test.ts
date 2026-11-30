import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import fs from 'node:fs/promises'
import { createServer, preview, type PreviewServer, type ViteDevServer } from 'vite'
import { describe, test } from 'vite-plus/test'
import { kxed } from '../dist/kxed-vite.ts'
import { runCommandCapture } from '../src/build.ts'
import { EVENT_LIMIT_MS, SHUTDOWN_TIMEOUT_MS } from '../test/limits.ts'
import { createTempWorkspace, extractCookieHeader, extractPort, isProcessAlive, pollUntil, readAddrInfo, requireWebSpaBin } from './support.ts'

describe('vite-plugin safety defaults, contract sync, and preview attach (T10, T11, T14)', () => {
  test('T10: rejects LAN host, production KXED_ENV, and non-loopback bind by default', async () => {
    const bin = requireWebSpaBin()
    const ws = await createTempWorkspace('kxed-vite-t10-')
    try {
      await assert.rejects(
        () =>
          createServer({
            configFile: false,
            root: ws.webDir,
            logLevel: 'silent',
            server: { host: '0.0.0.0', port: 0 },
            plugins: [kxed({ backend: { cwd: ws.root, bin, addrFile: ws.addrFile, watch: [], watchConfig: [] } })],
          }),
        /allowLan/,
      )

      await assert.rejects(
        () =>
          createServer({
            configFile: false,
            root: ws.webDir,
            logLevel: 'silent',
            server: { host: '127.0.0.1', port: 0 },
            plugins: [
              kxed({
                backend: {
                  cwd: ws.root,
                  bin,
                  addrFile: ws.addrFile,
                  env: { KXED_ENV: 'production' },
                  watch: [],
                  watchConfig: [],
                },
              }),
            ],
          }),
        /KXED_ENV/,
      )

      await assert.rejects(
        () =>
          createServer({
            configFile: false,
            root: ws.webDir,
            logLevel: 'silent',
            server: { host: '127.0.0.1', port: 0 },
            plugins: [
              kxed({
                backend: {
                  cwd: ws.root,
                  bin,
                  addrFile: ws.addrFile,
                  env: { KXED__SERVER__HTTP__BIND: '0.0.0.0:18080' },
                  watch: [],
                  watchConfig: [],
                },
              }),
            ],
          }),
        /回环/,
      )
    } finally {
      await ws.cleanup()
    }
  })

  test('T11: offline rpc describe stdout is pure JSON and matches /_rpc/_describe and synced types output', async () => {
    const bin = requireWebSpaBin()
    const ws = await createTempWorkspace('kxed-vite-t11-')
    let server: ViteDevServer | null = null

    try {
      const descRes = await runCommandCapture(bin, ['rpc', 'describe'], ws.root, { ...process.env } as Record<string, string>)
      assert.equal(descRes.code, 0, descRes.stderr)
      const offlineDesc = JSON.parse(descRes.stdout) as unknown

      const tsRes = await runCommandCapture(bin, ['rpc', 'ts', '-', '-'], ws.root, { ...process.env } as Record<string, string>, descRes.stdout)
      assert.equal(tsRes.code, 0, tsRes.stderr)

      server = await createServer({
        configFile: false,
        root: ws.webDir,
        logLevel: 'silent',
        server: { host: '127.0.0.1', port: 0 },
        plugins: [
          kxed({
            backend: {
              cwd: ws.root,
              bin,
              addrFile: ws.addrFile,
              watch: [],
              watchConfig: [],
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

      const loginRes = await fetch(`${viteOrigin}/api/login`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Origin: viteOrigin },
        body: JSON.stringify({ username: 'alice' }),
      })
      assert.equal(loginRes.status, 200)
      const cookie = extractCookieHeader(loginRes)

      const httpRes = await fetch(`${viteOrigin}/_rpc/_describe`, {
        headers: { Cookie: cookie },
      })
      assert.equal(httpRes.status, 200)
      const onlineDesc = (await httpRes.json()) as unknown
      assert.deepEqual(offlineDesc, onlineDesc)

      const generated = await pollUntil(() => fs.readFile(ws.typesOut, 'utf8').catch(() => null), EVENT_LIMIT_MS, 'synced kxed-rpc.ts')
      assert.equal(generated, tsRes.stdout)
    } finally {
      if (server) await server.close()
      await ws.cleanup()
    }
  })

  test('T14: vite preview attach mode proxies /_rpc to running backend', async () => {
    const bin = requireWebSpaBin()
    const ws = await createTempWorkspace('kxed-vite-t14-')
    let previewServer: PreviewServer | null = null

    const child = spawn(bin, ['serve'], {
      cwd: ws.root,
      env: {
        ...process.env,
        KXED__SERVER__HTTP__BIND: '127.0.0.1:0',
        KXED__SERVER__ADDR_FILE: ws.addrFile,
        KXED__SERVER__SHUTDOWN__DRAIN_DELAY: '0s',
      },
      stdio: 'ignore',
    })

    try {
      const addr = await pollUntil(() => readAddrInfo(ws.addrFile), EVENT_LIMIT_MS, 'preview backend addr_file')
      assert.ok(addr.http.startsWith('127.0.0.1:'))

      previewServer = await preview({
        configFile: false,
        root: ws.webDir,
        logLevel: 'silent',
        preview: { host: '127.0.0.1', port: 0 },
        plugins: [
          kxed({
            backend: { mode: 'attach', addrFile: ws.addrFile },
            proxy: { prefixes: ['/_rpc'] },
          }),
        ],
      })

      const previewPort = extractPort(previewServer.httpServer)
      const res = await fetch(`http://127.0.0.1:${previewPort}/_rpc/board.status`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Origin: `http://127.0.0.1:${previewPort}` },
        body: '{}',
      })
      assert.equal(res.status, 200)
      const body = (await res.json()) as { tasks: unknown[] }
      assert.ok(Array.isArray(body.tasks))
    } finally {
      if (previewServer) await previewServer.close()
      if (child.pid && isProcessAlive(child.pid)) {
        child.kill('SIGTERM')
        await pollUntil(() => (!isProcessAlive(child.pid!) ? true : null), SHUTDOWN_TIMEOUT_MS, 'preview backend exit').catch(() => {
          child.kill('SIGKILL')
        })
      }
      await ws.cleanup()
    }
  })
})
