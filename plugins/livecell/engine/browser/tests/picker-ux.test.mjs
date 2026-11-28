import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const asset = (path) => readFileSync(fileURLToPath(new URL(path, import.meta.url)), 'utf8')
const STYLES = `<style>[x-cloak]{display:none!important}${asset('../../assets/tokens.css')}${asset('../../assets/motion.css')}${asset('../../assets/actions.css')}${asset('../../../sdui/assets/pickers.css')}${asset('../../../sdui/assets/datetime.css')}${asset('../../../sdui/assets/select-dropdown.css')}${asset('../../../sdui/assets/tree.css')}${asset('../../../sdui/assets/panel.css')}</style>`

async function within(body, run, options = {}) {
  const opened = await openPage(browser, body, { head: STYLES, ...options })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('DatePicker closes reliably on Escape during enter transition, after settle and when requestAnimationFrame is stalled', async () => {
  const days = Array.from({ length: 7 }, (_, i) => `<button id="d${i + 1}" type="button" class="kxed-calendar-day" aria-selected="${i === 2}">${i + 1}</button>`).join('')
  const body = `
    <div id="picker" class="kxed-date-picker" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
      <div class="kxed-input-wrap">
        <input id="date-in" class="kxed-input" x-on:focus="open = true" x-on:click="open = true">
        <button id="date-btn" type="button" class="kxed-date-trigger" x-on:click="open = !open">Calendar</button>
      </div>
      <div id="cal" class="kxed-calendar" data-kxed-calendar-view="day" x-show="open" x-cloak x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">${days}</div>
    </div>`
  await within(body, async (page) => {
    await page.click('#date-btn')
    await reaches(page, '', 'd3')
    await page.keyboard.press('Escape')
    await reaches(page, '#cal', false)
    await reaches(page, '', 'date-btn')

    await page.click('#date-btn')
    await reaches(page, '', 'd3')
    await page.waitForTimeout(250)
    await page.keyboard.press('Escape')
    await reaches(page, '#cal', false)
    await reaches(page, '', 'date-btn')

    // 模拟窗口被遮挡导致 requestAnimationFrame 停摆，开合与 Escape 依然在超时兜底下完成。
    await page.evaluate(() => {
      window.requestAnimationFrame = () => 0
      document.getElementById('date-btn').click()
    })
    await page.waitForFunction(() => document.activeElement?.id === 'd3', null, { polling: 20 })
    await page.evaluate(() => {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    })
    await page.waitForFunction(() => document.getElementById('cal').getClientRects().length === 0, null, { polling: 20 })
    await page.waitForFunction(() => document.activeElement?.id === 'date-btn', null, { polling: 20 })
  })
})

test('scroll lock clears across viewport breakpoints, modal teardown, page navigation and expired notice', async () => {
  const panelBody = `
    <div id="panel" class="kxed-panel" data-kxed-layout="side" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" x-data="kxedSidebar()" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
      <div class="kxed-panel-backdrop" x-cloak x-show="narrow && sidebar" x-on:click="close()"></div>
      <aside id="kxed-panel-sidebar" class="kxed-panel-sidebar" x-ref="sidebar"><a id="nav-link" href="#x">Item</a></aside>
      <div class="kxed-panel-main"><header class="kxed-panel-topbar"><button id="toggle" type="button" class="kxed-panel-toggle" x-ref="toggle" x-on:click="toggle()">Toggle</button></header></div>
    </div>`
  await within(
    panelBody,
    async (page) => {
      await page.waitForFunction(() => document.getElementById('panel').dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await page.waitForFunction(() => document.documentElement.hasAttribute('data-kxed-scroll-lock'))
      await page.waitForFunction(() => document.getElementById('kxed-panel-sidebar').getBoundingClientRect().left >= -1)
      await page.setViewportSize({ width: 1440, height: 900 })
      await page.waitForFunction(() => !document.documentElement.hasAttribute('data-kxed-scroll-lock'))
    },
    { viewport: { width: 390, height: 844 } },
  )

  const modalBody = `
    <div id="wrap">
      <div id="modal-scope" x-data="kxedDisclosure({open:true, trigger:'mt', panel:'mp'})">
        <button id="mt" type="button" x-ref="mt">open</button>
        <div id="mp" class="kxed-modal" role="dialog" x-ref="mp" x-show="open"><button type="button" x-on:click="close()">ok</button></div>
      </div>
    </div>`
  await within(modalBody, async (page) => {
    await page.waitForFunction(() => document.documentElement.hasAttribute('data-kxed-scroll-lock'))
    await page.evaluate(() => {
      window.Alpine.morph(document.getElementById('wrap'), '<div id="wrap"><p>navigated</p></div>')
    })
    await page.waitForFunction(() => !document.documentElement.hasAttribute('data-kxed-scroll-lock'))
    await page.evaluate(() => {
      const expired = document.createElement('div')
      expired.className = 'kxed-expired'
      expired.textContent = 'Expired'
      document.body.append(expired)
      window.dispatchEvent(new Event('resize'))
    })
  })
})

test('narrow right-edge triggers align .kxed-select-dropdown and .kxed-tree-select-panel to inline-end within viewport', async () => {
  const body = `
    <div style="display:flex;justify-content:flex-end;padding-inline:12px">
      <div id="sel" class="kxed-select-panel kxed-picker-root" style="width:72px" x-data="kxedPicker({search:''})">
        <button id="sel-btn" type="button" class="kxed-select-trigger" x-on:click="open = !open">Filter</button>
        <div id="sel-pop" class="kxed-select-dropdown" style="width:220px" x-show="open" x-cloak><button type="button" class="kxed-select-option">Long option text</button></div>
      </div>
      <div id="tree" class="kxed-picker-root kxed-tree-select" style="width:72px;margin-inline-start:8px" x-data="kxedPicker()">
        <div id="tree-btn" class="kxed-input kxed-tree-select-trigger" role="combobox" tabindex="0" x-on:click="open = !open">Tree</div>
        <div id="tree-pop" class="kxed-tree-select-panel" style="width:220px" x-show="open" x-cloak><div class="kxed-tree"><div role="treeitem" tabindex="0">Branch node</div></div></div>
      </div>
    </div>`
  await within(
    body,
    async (page) => {
      await page.click('#sel-btn')
      await page.waitForFunction(() => document.getElementById('sel-pop').getAttribute('data-kxed-align') === 'end')
      const selRight = await page.evaluate(() => document.getElementById('sel-pop').getBoundingClientRect().right <= document.documentElement.clientWidth)
      assert.equal(selRight, true)

      await page.click('#tree-btn')
      await page.waitForFunction(() => document.getElementById('tree-pop').getAttribute('data-kxed-align') === 'end')
      const treeRight = await page.evaluate(() => document.getElementById('tree-pop').getBoundingClientRect().right <= document.documentElement.clientWidth)
      assert.equal(treeRight, true)
    },
    { viewport: { width: 390, height: 844 } },
  )
})
