import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLE = ['tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const shell = `<div class="kxed-panel" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" data-kxed-drawer="closed"><aside class="kxed-panel-sidebar"><div id="floating" style="position: fixed; left: 0; top: 0; width: 10px; height: 10px"></div></aside><div class="kxed-panel-main">b</div></div>`

const SIDES: [string, number, number][] = [
  ['ltr', -320, 0],
  ['rtl', 390, 70],
]
for (const [dir, closed, opened] of SIDES) {
  it(`窄屏侧栏抽屉在 ${dir} 页面从行首一侧滑入，打开后里面的 fixed 浮层仍按视口定位`, async () => {
    const view = await openPage(browser, `<div dir="${dir}">${shell}</div>`, {
      head: '<link rel="stylesheet" href="/ux.css">',
      files: { '/ux.css': { type: 'text/css', body: STYLE } },
    })
    try {
      await view.page.setViewportSize({ width: 390, height: 800 })
      const left = (selector: string) => view.page.evaluate((s) => Math.round(window.element(s).getBoundingClientRect().left), selector)
      expect(await left('.kxed-panel-sidebar')).toBe(closed)
      await view.page.evaluate(() => window.element('.kxed-panel').setAttribute('data-kxed-drawer', 'open'))
      expect(await left('.kxed-panel-sidebar')).toBe(opened)
      expect(await left('#floating')).toBe(0)
      expect(await view.failures()).toStrictEqual([])
    } finally {
      await view.close()
    }
  })
}
