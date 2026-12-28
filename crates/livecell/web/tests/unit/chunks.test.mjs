import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { MAX_RESPONSE_BYTES } from '../../src/protocol/limits.ts'
import { MessageAssembler } from '../../src/transports/chunks.ts'

function base64(bytes) {
  return btoa(String.fromCharCode(...bytes))
}

test('message assembler restores ordered chunked JSON and bounds invalid transfers', () => {
  const assembler = new MessageAssembler()
  const json = JSON.stringify({ version: 1, html: '页面'.repeat(100) })
  const bytes = new TextEncoder().encode(json)
  // 切在多字节 UTF-8 字符中间，证明解码按字节拼接而不是按字符串拼接。
  const parts = [base64(bytes.subarray(0, 100)), base64(bytes.subarray(100))]
  assert.deepEqual(assembler.accept({ $kxed: 'chunk', id: 'abc-123', index: 1, total: 2, encoding: 'base64', data: parts[1] }), { handled: true })
  assert.deepEqual(assembler.accept({ $kxed: 'chunk', id: 'abc-123', index: 0, total: 2, encoding: 'base64', data: parts[0] }), { handled: true, value: JSON.parse(json) })
  assert.throws(() => assembler.accept({ $kxed: 'chunk', id: '../bad', index: 0, total: 1, encoding: 'base64', data: '' }), /Invalid Livecell chunk frame/)
})

function chunk(id, index, total, data = 'AA==', encoding = 'base64') {
  return { $kxed: 'chunk', id, index, total, encoding, data }
}

test('message assembler rejects the retired hex encoding and malformed base64', () => {
  const assembler = new MessageAssembler()
  assert.throws(() => assembler.accept(chunk('abc-0', 0, 1, '7b7d', 'hex')), /Invalid Livecell chunk frame/)
  for (const data of ['AAA', 'A===', 'AA=A', 'AA AA', 'AA-_', 42]) {
    assert.throws(() => assembler.accept(chunk('abc-0', 0, 1, data)), /Invalid Livecell chunk frame/, String(data))
  }
  assert.deepEqual(assembler.accept(chunk('abc-0', 0, 1, 'e30=')), { handled: true, value: {} })
})

test('message assembler fails closed when a transfer changes its chunk count or content', () => {
  const assembler = new MessageAssembler()
  assert.deepEqual(assembler.accept(chunk('abc-1', 0, 2)), { handled: true })
  assert.throws(() => assembler.accept(chunk('abc-1', 1, 3)), /chunk count changed during transfer/)

  assert.deepEqual(assembler.accept(chunk('abc-2', 0, 2, 'ew==')), { handled: true })
  assert.deepEqual(assembler.accept(chunk('abc-2', 0, 2, 'ew==')), { handled: true })
  assert.throws(() => assembler.accept(chunk('abc-2', 0, 2, 'fQ==')), /content changed during transfer/)
})

test('message assembler drops a transfer that exceeds the browser response limit', () => {
  const assembler = new MessageAssembler()
  const oversized = 'A'.repeat((Math.ceil(MAX_RESPONSE_BYTES / 3) + 1) * 4)
  assert.throws(() => assembler.accept(chunk('abc-3', 0, 2, oversized)), /exceeds the browser limit/)
  // 超限后该 id 的暂存必须被清掉：同一 id 以新的分片数重新开始不应再撞上 count changed。
  assert.deepEqual(assembler.accept(chunk('abc-3', 0, 3)), { handled: true })
})
