import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { launchBrowser } from '#tests/real-browser'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'

const css = ['tokens', 'tokens-components', 'infolist', 'descriptions'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('横排 card infolist 里的 inline 条目保持单行布局', async () => {
  const page = await browser.newPage({ viewport: { width: 900, height: 400 } })
  try {
    await page.setContent(`<style>${css}</style><dl class="kxed-infolist kxed-infolist-horizontal" data-kxed-surface="card"><div class="kxed-infolist-entry kxed-infolist-entry-inline"><dt class="kxed-infolist-entry-label">Team</dt><dd class="kxed-infolist-entry-value">core</dd></div></dl>`)
    const entry = page.locator('.kxed-infolist-entry')
    const layout = await entry.evaluate((element) => {
      const { display, flexWrap, alignItems, columnGap } = getComputedStyle(element)
      return { display, flexWrap, alignItems, columnGap }
    })
    expect(layout).toStrictEqual({ display: 'flex', flexWrap: 'wrap', alignItems: 'baseline', columnGap: '8px' })
    // x-show 写的是行内 display:none。
    const hidden = await entry.evaluate((element: HTMLElement) => {
      element.style.display = 'none'
      return getComputedStyle(element).display
    })
    expect(hidden).toBe('none')
  } finally {
    await page.close()
  }
})
