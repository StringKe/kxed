import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { bootstrap } from '../bootstrap.ts'

test('bootstrap leaves an already installed runtime untouched', () => {
  const installed = { marker: 'first' }
  const previous = globalThis.window
  globalThis.window = { $kxed: installed }
  try {
    bootstrap()
    bootstrap()
    assert.equal(globalThis.window.$kxed, installed)
  } finally {
    globalThis.window = previous
  }
})
