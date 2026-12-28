import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { bootstrap } from '../../src/bootstrap.ts'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'

test('bootstrap leaves an already started runtime untouched', () => {
  const previous = globalThis.window
  globalThis.window = { __kxedRuntime: true }
  try {
    bootstrap([])
    assert.deepEqual(Object.keys(globalThis.window), ['__kxedRuntime'])
  } finally {
    globalThis.window = previous
  }
})

test('the runtime refuses to start after Alpine because the CSP build would treat $kxed as a global', () => {
  const previous = [globalThis.window, globalThis.document]
  globalThis.window = { Alpine: {}, addEventListener() {} }
  globalThis.document = { addEventListener() {} }
  try {
    assert.throws(() => new PageSession(new KxedHooks()).start(), /must load before Alpine/)
  } finally {
    ;[globalThis.window, globalThis.document] = previous
  }
})
