import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { useBrowser } from '#tests/within'
import { formatRemaining } from '../countdown'

const within = useBrowser()

test('kxedCountdown renders the remaining time from data attributes every second', async () => {
  const deadline = Date.now() + 3_725_000
  const body = `<time id="clock" data-kxed-deadline="${deadline}" data-kxed-format="HH:mm:ss" x-data="kxedCountdown()" x-text="text">--</time>`
  await within(body, async (page) => {
    assert.match(await page.textContent('#clock'), /^01:02:0[0-5]$/)
  })
  assert.equal(formatRemaining(90_061_000, 'D HH:mm:ss'), '1 01:01:01')
  assert.equal(formatRemaining(90_061_000, 'HH:mm'), '25:01')
})
