import assert from 'node:assert/strict'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { describe, test } from 'vite-plus/test'
import { atomicWriteIfChanged, diffContract } from '../src/contract.ts'

describe('contract diff and atomic write', () => {
  test('atomicWriteIfChanged skips write when bytes match and replaces atomically on change', async () => {
    const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'kxed-contract-'))
    const outPath = path.join(tmpDir, 'src', 'kxed-rpc.ts')
    try {
      const first = await atomicWriteIfChanged(outPath, 'export const API_VERSION = 1\n')
      assert.equal(first.written, true)
      assert.equal(first.previous, null)

      const statBefore = await fs.stat(outPath)
      const second = await atomicWriteIfChanged(outPath, 'export const API_VERSION = 1\n')
      assert.equal(second.written, false)
      const statAfter = await fs.stat(outPath)
      assert.equal(statAfter.mtimeMs, statBefore.mtimeMs)

      const third = await atomicWriteIfChanged(outPath, 'export const API_VERSION = 2\n')
      assert.equal(third.written, true)
      assert.equal(third.previous, 'export const API_VERSION = 1\n')
      assert.equal(await fs.readFile(outPath, 'utf8'), 'export const API_VERSION = 2\n')

      const entries = await fs.readdir(path.dirname(outPath))
      assert.deepEqual(entries, ['kxed-rpc.ts'])
    } finally {
      await fs.rm(tmpDir, { recursive: true, force: true })
    }
  })

  test('diffContract detects API_VERSION change and added/removed procedures', () => {
    const prev = `
export const API_VERSION = 1
export function a() { return transport.call('orders.create', {}) }
export function b() { return transport.stream('orders.feed', {}) }
`
    const next = `
export const API_VERSION = 2
export function a() { return transport.call('orders.create', {}) }
export function c() { return transport.call('users.list', {}) }
`
    const summary = diffContract(prev, next)
    assert.equal(summary.changed, true)
    assert.equal(summary.apiVersionChanged, true)
    assert.deepEqual(summary.added, ['users.list'])
    assert.deepEqual(summary.removed, ['orders.feed'])

    const same = diffContract(next, next)
    assert.equal(same.changed, false)
    assert.equal(same.apiVersionChanged, false)
  })
})
