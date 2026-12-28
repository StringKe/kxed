import assert from 'node:assert/strict'
import { afterEach, test } from 'vite-plus/test'
import { cssMilliseconds } from '../../src/dom/css-time.ts'
import { isRtl } from '../../src/dom/direction.ts'

const style = (value) => ({ getPropertyValue: () => value })
const original = globalThis.getComputedStyle

afterEach(() => {
  globalThis.getComputedStyle = original
})

test('cssMilliseconds returns the caller fallback when the token is missing or malformed', () => {
  assert.equal(cssMilliseconds(style('0.2s'), '--t'), 200)
  assert.equal(cssMilliseconds(style(''), '--t'), 0)
  assert.equal(cssMilliseconds(style(''), '--t', 150), 150)
  assert.ok(Number.isNaN(cssMilliseconds(style('abc'), '--t', NaN)))
})

test('isRtl reads computed direction and falls back to the nearest dir attribute', () => {
  const element = (dir) => ({ closest: () => (dir ? { getAttribute: () => dir } : null) })
  globalThis.getComputedStyle = () => ({ direction: 'rtl' })
  assert.equal(isRtl(element(null)), true)
  globalThis.getComputedStyle = () => {
    throw new Error('no style engine')
  }
  assert.equal(isRtl(element('RTL')), true)
  assert.equal(isRtl(element('ltr')), false)
  assert.equal(isRtl(element(null)), false)
  globalThis.getComputedStyle = undefined
  assert.equal(isRtl(element('rtl')), true)
})
