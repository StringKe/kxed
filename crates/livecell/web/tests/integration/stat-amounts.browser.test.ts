import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { expectAccessible } from '#tests/axe'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { Browser } from 'playwright-core'

const sheets = ['tokens', 'tokens-components', 'widget', 'display']
const head = `<style>${sheets.map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')}</style>`
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 结构与 Stat::amounts 的输出一致。
const amounts = (texts: string[]) => `<span class="kxed-stat-value kxed-stat-amounts" style="--kxed-stat-chars:${Math.max(...texts.map((text) => text.length))}" role="list">${texts.map((text) => `<span role="listitem">${text}</span>`).join(' ')}</span>`
const card = (id: string, width: number, value: string) => `<div class="kxed-stat" id="${id}" style="width:${width}px"><span class="kxed-stat-label">${id}</span>${value}</div>`
const many = ['INR 423.45', 'USDT 12.500000', 'VND 50,000']
const url = `https://example.test/${'a'.repeat(120)}`

it('多段金额每段不拆、窄卡缩字号不溢出，长网址仍在卡内折行', async () => {
  const body = [
    card('narrow', 188, amounts(many)),
    card('tiny', 120, amounts(many)),
    card('wide', 600, amounts(many)),
    card('row', 188, `<div class="kxed-stat-value-row"><span class="kxed-stat-trend kxed-stat-trend-up"></span>${amounts(many)}</div>`),
    card('url', 188, `<span class="kxed-stat-value">${url}</span>`),
  ].join('')
  const { page, close } = await openPage(browser, body, { head, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    const read = (id: string) =>
      page.locator(`#${id}`).evaluate((stat) => ({
        overflow: stat.scrollWidth - stat.clientWidth,
        end: stat.getBoundingClientRect().right - parseFloat(getComputedStyle(stat).paddingRight),
        items: [...stat.querySelectorAll('[role="listitem"]')].map((item) => ({ rects: item.getClientRects().length, right: item.getBoundingClientRect().right, size: parseFloat(getComputedStyle(item).fontSize) })),
      }))
    for (const id of ['narrow', 'tiny', 'wide', 'row']) {
      const { overflow, end, items } = await read(id)
      expect(overflow, id).toBeLessThanOrEqual(0)
      expect(
        items.map((item) => item.rects),
        id,
      ).toStrictEqual([1, 1, 1])
      for (const item of items) expect(item.right, JSON.stringify({ id, end, items })).toBeLessThanOrEqual(end + 0.5)
      if (id === 'wide') expect(items[0]?.size).toBe(30)
      else expect(items[0]?.size, id).toBeLessThan(30)
    }
    expect((await read('url')).overflow).toBeLessThanOrEqual(0)
    // 30px 字号、1.15 行高：高过两行说明网址确实折行了。
    expect(await page.locator('#url .kxed-stat-value').evaluate((value) => value.getBoundingClientRect().height)).toBeGreaterThan(69)
    expect(await page.locator('#narrow').ariaSnapshot()).toContain('- listitem: USDT 12.500000')
    await expectAccessible(page)
  } finally {
    await close()
  }
})
