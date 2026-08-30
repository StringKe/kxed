import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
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
  assert.throws(() => assembler.accept({ $kxed: 'chunk', id: '../bad', index: 0, total: 1, encoding: 'hex', data: '' }), /Invalid Livewire chunk frame/)
})
