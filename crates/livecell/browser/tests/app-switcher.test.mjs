import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function withPage(body, run) {
  const opened = await openPage(browser, body)
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const SWITCHER = `
<div id="switcher" class="kxed-fly-app-switcher" data-kxed-switcher-mode="launcher" data-kxed-switcher-open="false"
     x-data="kxedAppSwitcher()" x-bind:data-kxed-switcher-open="openAttr"
     x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
  <button id="trigger" type="button" class="kxed-fly-app-switcher-trigger"
          aria-haspopup="dialog" aria-controls="panel" aria-expanded="false"
          x-ref="trigger" x-bind:aria-expanded="openAttr"
          x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)">Hub</button>
  <div id="panel" class="kxed-fly-app-switcher-panel" role="dialog" tabindex="-1"
       x-ref="panel" x-show="open" x-cloak x-on:keydown="panelKey($event)">
    <div class="kxed-fly-app-switcher-search">
      <input id="search" type="search" x-ref="search" x-model="query" x-on:input="onSearch()">
      <button id="clear" type="button" x-show="hasQuery" x-on:click="clearSearch()">Clear</button>
    </div>
    <section id="cat-core" data-kxed-app-category="">
      <a id="app-hub" class="kxed-fly-app-item" href="/hub" data-kxed-app-item="" data-kxed-app-search="hub gw_hub core">Hub</a>
    </section>
    <section id="cat-growth" data-kxed-app-category="">
      <div id="folder-mini" class="kxed-fly-app-folder" data-kxed-app-folder="folder-1-0" data-kxed-folder-open="false">
        <button id="folder-btn" type="button" class="kxed-fly-app-folder-trigger"
                aria-expanded="false" x-on:click="toggleFolder($event)">MiniApps</button>
        <div id="folder-body" class="kxed-fly-app-folder-body" inert>
          <a id="app-oracle" class="kxed-fly-app-item" href="/oracle" data-kxed-app-item=""
             data-kxed-app-search="shubh oracle gw_miniapp_shubh_oracle miniapps">Shubh Oracle</a>
        </div>
      </div>
    </section>
    <p id="empty" x-show="empty" x-cloak>No matching applications</p>
  </div>
</div>
`

test('kxedAppSwitcher works under Alpine CSP: search auto-expands folders, clear/Escape restores state', async () => {
  await withPage(SWITCHER, async (page) => {
    await page.click('#trigger')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'true')
    assert.equal(await page.getAttribute('#trigger', 'aria-expanded'), 'true')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'false')
    assert.equal(await page.evaluate(() => document.getElementById('folder-body').hasAttribute('inert')), true)

    // 搜索命中折叠子目录中的 MiniApp -> 自动展开目录并隐藏未命中分类
    await page.fill('#search', 'shubh')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'true')
    assert.equal(await page.evaluate(() => document.getElementById('folder-body').hasAttribute('inert')), false)
    assert.equal(await page.evaluate(() => document.getElementById('cat-core').hidden), true)
    assert.equal(await page.evaluate(() => document.getElementById('app-oracle').hidden), false)
    assert.equal(await page.isVisible('#empty'), false)

    // 搜索无命中 -> 显示空态
    await page.fill('#search', 'not-found-app')
    await reaches(page, '#empty', true)
    assert.equal(await page.isVisible('#empty'), true)

    // 首次 Escape 清空搜索并恢复目录原始折叠态，不关闭面板
    await page.keyboard.press('Escape')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'true')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'false')
    assert.equal(await page.evaluate(() => document.getElementById('cat-core').hidden), false)

    // 手动点击目录按钮展开，面板保持打开
    await page.click('#folder-btn')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'true')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'true')

    // 二次 Escape 关闭面板并归还焦点至 trigger
    await page.keyboard.press('Escape')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'false')
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'trigger')
  })
})
