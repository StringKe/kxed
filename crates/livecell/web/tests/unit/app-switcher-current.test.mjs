import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const apps = Array.from({ length: 24 }, (_, i) => `<a href="/a${i}" class="kxed-fly-app-item${i === 23 ? ' kxed-fly-app-current' : ''}" data-kxed-app-item=""${i === 23 ? ' aria-current="true" id="current"' : ''} style="height:64px">App ${i}</a>`).join('')
const body = `<div class="kxed-fly"><header class="kxed-panel-topbar"><div id="switcher" class="kxed-fly-app-switcher" data-kxed-switcher-mode="panel" data-kxed-switcher-open="false"
  x-data="kxedAppSwitcher()" x-bind:data-kxed-switcher-open="openAttr" x-on:click.outside="close()">
  <button id="trigger" type="button" class="kxed-fly-app-switcher-trigger" x-ref="trigger" x-on:click="toggle()">Hub</button>
  <div id="panel" class="kxed-fly-app-switcher-panel" role="dialog" tabindex="-1" x-ref="panel" x-show="open" x-cloak>
    <div class="kxed-fly-app-switcher-body"><div class="kxed-fly-app-switcher-group">${apps}</div></div>
    <div class="kxed-fly-app-switcher-footer"><a class="kxed-fly-app-switcher-launcher" href="/hub">Launcher</a></div>
  </div></div></header></div>`

test('窄屏应用切换器打开后，当前应用完整落在滚动区内，不被页脚遮住', async () => {
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css', 'app-switcher.css') } },
    viewport: { width: 390, height: 780 },
  })
  try {
    const { page } = opened
    await page.click('#trigger')
    await nextFrame(page)
    await page.waitForFunction(() => document.querySelector('.kxed-fly-app-switcher-body').scrollTop > 0)
    const {
      item,
      body: scroller,
      footer,
    } = await page.evaluate(() => {
      const rect = (selector) => document.querySelector(selector).getBoundingClientRect().toJSON()
      return { item: rect('#current'), body: rect('.kxed-fly-app-switcher-body'), footer: rect('.kxed-fly-app-switcher-footer') }
    })
    assert.ok(item.bottom <= scroller.bottom && item.bottom <= footer.top, `当前应用底边 ${item.bottom}，滚动区底边 ${scroller.bottom}，页脚顶边 ${footer.top}`)
    assert.ok(item.top >= scroller.top)
  } finally {
    await opened.close()
  }
})
