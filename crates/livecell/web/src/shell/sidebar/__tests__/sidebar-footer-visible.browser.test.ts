import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

// 结构与 sdui/panel/tests/layouts/shells.rs 的服务端渲染断言一致：裸文本页尾包在 .kxed-panel-sidebar-footer-content 里。
const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const launcher = '<a class="kxed-sidebar-launcher-link" href="/apps">Workspace</a>'
const panel = (footer: string) => `<div class="kxed-panel"><aside class="kxed-panel-sidebar"><div class="kxed-panel-sidebar-body">nav</div><div class="kxed-panel-sidebar-footer" id="footer">${footer}</div></aside></div>`

const FOOTERS: [string, string, boolean][] = [
  ['下游页尾与启动器链接并存时桌面宽度显示页尾', `${launcher}<div class="kxed-panel-sidebar-footer-content" id="mark">演示数据</div>`, true],
  ['只有启动器链接时桌面宽度隐藏页尾', launcher, false],
]
for (const [name, footer, visible] of FOOTERS) {
  it(`${name}`, async () => {
    const opened = await openPage(browser, panel(footer), {
      runtime: false,
      head: '<link rel="stylesheet" href="/ux.css">',
      viewport: { width: 1440, height: 800 },
      files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css') } },
    })
    try {
      const shown = await opened.page.evaluate(() => getComputedStyle(window.element('#footer')).display !== 'none')
      expect(shown).toBe(visible)
      if (visible) expect(defined(await opened.page.locator('#mark').boundingBox(), '页尾内容的位置').height > 0, '页尾内容不可见').toBeTruthy()
    } finally {
      await opened.close()
    }
  })
}
