import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'
import { formatRemaining } from '../countdown'

const within = useBrowser()

it('kxedCountdown 按 data 属性每秒渲染剩余时间', async () => {
  const deadline = Date.now() + 3_725_000
  const body = `<time id="clock" data-kxed-deadline="${deadline}" data-kxed-format="HH:mm:ss" x-data="kxedCountdown()" x-text="text">--</time>`
  await within(body, async (page) => {
    expect(await page.textContent('#clock')).toMatch(/^01:02:0[0-5]$/)
  })
  expect(formatRemaining(90_061_000, 'D HH:mm:ss')).toBe('1 01:01:01')
  expect(formatRemaining(90_061_000, 'HH:mm')).toBe('25:01')
})
