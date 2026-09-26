import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { MAX_RESPONSE_BYTES } from '../protocol/limits.ts'
import { MessageAssembler } from '../transports/chunks.ts'

function hex(value) {
  return [...new TextEncoder().encode(value)].map((byte) => byte.toString(16).padStart(2, '0')).join('')
}

test('message assembler restores ordered chunked JSON and bounds invalid transfers', () => {
  const assembler = new MessageAssembler()
  const json = JSON.stringify({ version: 1, html: '页面'.repeat(100) })
  const encoded = hex(json)
  const parts = [encoded.slice(0, 200), encoded.slice(200)]
  assert.deepEqual(assembler.accept({ $kxed: 'chunk', id: 'abc-123', index: 1, total: 2, encoding: 'hex', data: parts[1] }), { handled: true })
  assert.deepEqual(assembler.accept({ $kxed: 'chunk', id: 'abc-123', index: 0, total: 2, encoding: 'hex', data: parts[0] }), { handled: true, value: JSON.parse(json) })
  assert.throws(() => assembler.accept({ $kxed: 'chunk', id: '../bad', index: 0, total: 1, encoding: 'hex', data: '' }), /Invalid Livecell chunk frame/)
})

function chunk(id, index, total, data = '00') {
  return { $kxed: 'chunk', id, index, total, encoding: 'hex', data }
}

test('message assembler fails closed when a transfer changes its chunk count or content', () => {
  const assembler = new MessageAssembler()
  assert.deepEqual(assembler.accept(chunk('abc-1', 0, 2)), { handled: true })
  assert.throws(() => assembler.accept(chunk('abc-1', 1, 3)), /chunk count changed during transfer/)

  assert.deepEqual(assembler.accept(chunk('abc-2', 0, 2, '7b')), { handled: true })
  assert.deepEqual(assembler.accept(chunk('abc-2', 0, 2, '7b')), { handled: true })
  assert.throws(() => assembler.accept(chunk('abc-2', 0, 2, '7d')), /content changed during transfer/)
})

test('message assembler drops a transfer that exceeds the browser response limit', () => {
  const assembler = new MessageAssembler()
  const oversized = '0'.repeat(MAX_RESPONSE_BYTES * 2 + 2)
  assert.throws(() => assembler.accept(chunk('abc-3', 0, 2, oversized)), /exceeds the browser limit/)
  // 超限后该 id 的暂存必须被清掉：同一 id 以新的分片数重新开始不应再撞上 count changed。
  assert.deepEqual(assembler.accept(chunk('abc-3', 0, 3)), { handled: true })
})
