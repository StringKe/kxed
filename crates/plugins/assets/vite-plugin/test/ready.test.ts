import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { describe, test } from 'vite-plus/test'
import { parseAddrFile, pickFreePort, readyzUrl, waitForBackendReady } from '../src/ready.ts'
import { POLL_INTERVAL_MS, READY_TIMEOUT_MS, SHORT_WAIT_MS } from './limits.ts'

describe('addr_file parsing and readiness probe', () => {
  test('parseAddrFile validates required fields and prefers management port for /readyz', () => {
    const valid = parseAddrFile(
      JSON.stringify({
        http: '127.0.0.1:8080',
        ws: null,
        tcp: {},
        udp: {},
        management: '127.0.0.1:9090',
        fabric_cluster: null,
        fabric_gossip: null,
        pid: 4242,
      }),
    )
    assert.ok(valid)
    assert.equal(valid.pid, 4242)
    assert.equal(readyzUrl(valid), 'http://127.0.0.1:9090/readyz')

    const noMgmt = parseAddrFile(JSON.stringify({ http: '127.0.0.1:8080', pid: 100 }))
    assert.ok(noMgmt)
    assert.equal(readyzUrl(noMgmt), 'http://127.0.0.1:8080/readyz')

    assert.equal(parseAddrFile('not json'), null)
    assert.equal(parseAddrFile(JSON.stringify({ http: '127.0.0.1:8080', pid: 'abc' })), null)
  })

  test('waitForBackendReady waits for matching pid and readyz probe', async () => {
    const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-ready-'))
    const addrPath = path.join(tmpDir, 'addr.json')
    try {
      // 先写入旧进程的 pid，确认不会被误判就绪。
      await fs.writeFile(addrPath, JSON.stringify({ http: '127.0.0.1:8080', pid: 1111 }))

      let probed = 0
      setTimeout(() => {
        void fs.writeFile(addrPath, JSON.stringify({ http: '127.0.0.1:8080', pid: 2222 }))
      }, SHORT_WAIT_MS)

      const resolved = await waitForBackendReady({
        addrFile: addrPath,
        expectedPid: 2222,
        timeoutMs: READY_TIMEOUT_MS,
        pollIntervalMs: POLL_INTERVAL_MS,
        isAlive: () => true,
        probe: async () => {
          probed += 1
          return probed >= 2
        },
      })
      assert.equal(resolved.pid, 2222)
      assert.ok(probed >= 2)
    } finally {
      await fs.rm(tmpDir, { recursive: true, force: true })
    }
  })

  test('waitForBackendReady rejects immediately when child exits early', async () => {
    await assert.rejects(
      () =>
        waitForBackendReady({
          addrFile: '/nonexistent/addr.json',
          expectedPid: 9999,
          timeoutMs: READY_TIMEOUT_MS,
          pollIntervalMs: POLL_INTERVAL_MS,
          isAlive: () => false,
        }),
      /已退出/,
    )
  })

  test('pickFreePort returns a usable ephemeral port', async () => {
    const port = await pickFreePort('127.0.0.1')
    assert.ok(port > 0 && port < 65536)
  })
})
