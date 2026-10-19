import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { localTimeText } from '../extensions/local-time.ts'

test('zoned instants are rewritten in the viewer time zone with the server text shape', () => {
  assert.equal(localTimeText('2026-10-19T03:28:05Z', 'datetime', 'en-US', 'Asia/Shanghai'), '2026-10-19 11:28:05 GMT+8')
  assert.equal(localTimeText('2026-10-19T03:28Z', 'datetime', 'en-US', 'Asia/Shanghai'), '2026-10-19 11:28 GMT+8')
  assert.equal(localTimeText('2026-10-19 20:00:00+00:00', 'datetime', 'en-US', 'Asia/Shanghai'), '2026-10-20 04:00:00 GMT+8')
  assert.equal(localTimeText('2026-10-19T20:00:00.250-05:00', 'datetime', 'en-US', 'UTC'), '2026-10-20 01:00:00 UTC')
})

test('date style keeps only the viewer-local calendar date', () => {
  assert.equal(localTimeText('2026-10-19T20:00:00Z', 'date', 'zh-CN', 'Asia/Shanghai'), '2026-10-20')
})

test('naive or malformed values keep the server text', () => {
  for (const value of ['2026-10-19T03:28:05', '2026-10-19', '', 'yesterday', '2026-13-40T99:99:99Z']) {
    assert.equal(localTimeText(value, 'datetime', 'en-US', 'Asia/Shanghai'), null, value)
  }
})
