import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

// 结构与 sdui/panel/tests/layouts/shells.rs 的服务端渲染断言一致：裸文本页尾包在 .kxed-panel-sidebar-footer-content 里。
const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const launcher = '<a class="kxed-sidebar-launcher-link" href="/apps">Workspace</a>'
const panel = (footer) => `<div class="kxed-panel"><aside class="kxed-panel-sidebar"><div class="kxed-panel-sidebar-body">nav</div><div class="kxed-panel-sidebar-footer" id="footer">${footer}</div></aside></div>`

for (const [name, footer, visible] of [
  ['下游页尾与启动器链接并存时桌面宽度显示页尾', `${launcher}<div class="kxed-panel-sidebar-footer-content" id="mark">演示数据</div>`, true],
  ['只有启动器链接时桌面宽度隐藏页尾', launcher, false],
]) {
  test(name, async () => {
    const opened = await openPage(browser, panel(footer), {
      runtime: false,
      head: '<link rel="stylesheet" href="/ux.css">',
      viewport: { width: 1440, height: 800 },
      files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css') } },
    })
    try {
      const shown = await opened.page.evaluate(() => getComputedStyle(document.getElementById('footer')).display !== 'none')
      assert.equal(shown, visible)
      if (visible) assert.ok((await opened.page.locator('#mark').boundingBox()).height > 0, '页尾内容不可见')
    } finally {
      await opened.close()
    }
  })
}
