import assert from 'node:assert/strict'
import { afterEach, test } from 'vite-plus/test'
import { cssMilliseconds } from '../css-time'
import { isRtl } from '../direction'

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

test('isRtl reads the computed direction', () => {
  globalThis.getComputedStyle = (element) => ({ direction: element.direction })
  assert.equal(isRtl({ direction: 'rtl' }), true)
  assert.equal(isRtl({ direction: 'ltr' }), false)
})
