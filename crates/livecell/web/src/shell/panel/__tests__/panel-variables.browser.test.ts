import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const panel = (layout: string, state: string) => `<div class="kxed-panel" data-kxed-layout="${layout}" data-kxed-sidebar="${state}"><aside class="kxed-panel-sidebar">a</aside><div class="kxed-panel-main"><main class="kxed-panel-content"><div class="kxed-panel-content-inner">b</div></main></div></div>`

async function within(html: string, width: number, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, html, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css', 'panel-layouts.css') } },
  })
  try {
    await opened.page.setViewportSize({ width, height: 800 })
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('外层容器设置的侧栏宽度覆盖各布局默认值', async () => {
  const shells = panel('side', 'open') + panel('mix', 'open') + panel('side', 'collapsed')
  await within(`<div>${shells}</div><div style="--kxed-sidebar-width: 300px; --kxed-sidebar-collapsed: 80px">${shells}</div>`, 1200, async (page) => {
    const widths = await page.evaluate(() => [...document.querySelectorAll('.kxed-panel-sidebar')].map((el) => el.getBoundingClientRect().width))
    expect(widths).toStrictEqual([256, 220, 64, 300, 300, 80])
  })
})

const GAPS: [number, string][] = [
  [1200, '24px'],
  [390, '16px'],
]
for (const [width, normal] of GAPS) {
  it(`外层容器设置的内容间距覆盖 ${width}px 下的默认值`, async () => {
    const shell = panel('side', 'open')
    await within(`${shell}<div style="--kxed-panel-gap: 40px">${shell}</div>`, width, async (page) => {
      const gaps = await page.evaluate(() => [...document.querySelectorAll('.kxed-panel-content')].map((el) => [getComputedStyle(el).paddingTop, getComputedStyle(window.defined(el.firstElementChild)).rowGap]))
      expect(gaps).toStrictEqual([
        [normal, normal],
        ['40px', '40px'],
      ])
    })
  })
}
