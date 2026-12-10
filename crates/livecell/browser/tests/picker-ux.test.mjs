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
const STYLES = `<style>[x-cloak]{display:none!important}${asset('../../assets/tokens.css')}${asset('../../assets/motion.css')}${asset('../../assets/actions.css')}${asset('../../assets/pickers.css')}${asset('../../assets/datetime.css')}${asset('../../assets/select-dropdown.css')}${asset('../../assets/tree.css')}${asset('../../assets/panel.css')}</style>`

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

test('searchable select intercepts Enter in .kxed-options-search without submitting outer form', async () => {
  const body = `
    <form id="outer-form">
      <div class="kxed-select-panel" x-data="kxedPicker({search:''})">
        <button id="open-sel" type="button" class="kxed-select-trigger" x-on:click="open = true">Select</button>
        <div class="kxed-select-dropdown" x-show="open" x-cloak>
          <input id="opt-search" type="search" class="kxed-options-search" />
          <button id="opt-hidden" type="button" class="kxed-select-option" style="display:none">Hidden</button>
          <button id="opt-1" type="button" class="kxed-select-option">Alpha</button>
          <button id="opt-2" type="button" class="kxed-select-option">Beta</button>
        </div>
      </div>
    </form>`
  await within(body, async (page) => {
    await page.evaluate(() => {
      window.__submitted = 0
      window.__picked = []
      document.getElementById('outer-form').addEventListener('submit', (e) => {
        e.preventDefault()
        window.__submitted += 1
      })
      for (const id of ['opt-hidden', 'opt-1', 'opt-2']) {
        document.getElementById(id).addEventListener('click', () => window.__picked.push(id))
      }
    })
    await page.click('#open-sel')
    await page.waitForFunction(() => document.activeElement?.id === 'opt-search')
    await page.keyboard.press('Enter')
    assert.equal(await page.evaluate(() => window.__submitted), 0)
    assert.deepEqual(await page.evaluate(() => window.__picked), ['opt-1'])

    // Even when no options are visible, Enter in search must not submit outer form
    await page.evaluate(() => {
      document.getElementById('opt-1').style.display = 'none'
      document.getElementById('opt-2').style.display = 'none'
    })
    await page.focus('#opt-search')
    await page.keyboard.press('Enter')
    assert.equal(await page.evaluate(() => window.__submitted), 0)
  })
})

test('calendar supports PageUp/PageDown month flipping and cross-month arrow navigation', async () => {
  const body = `
    <div id="rp" class="kxed-date-picker kxed-range-picker" data-livecell-date-range data-kxed-range-month="2026-04" data-kxed-range-months='["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"]' data-kxed-first-day="1" x-data="kxedPicker()">
      <div class="kxed-input-wrap">
        <div class="kxed-date-range">
          <input type="text" data-kxed-range-part="start" />
          <input type="text" data-kxed-range-part="end" />
        </div>
        <button id="rp-open" type="button" class="kxed-date-trigger" x-on:click="open = !open">Open</button>
      </div>
      <input type="hidden" data-kxed-carrier />
      <div id="rp-cal" class="kxed-calendar kxed-range-calendar" data-kxed-calendar-view="day" x-show="open" x-cloak>
        <div class="kxed-calendar-header">
          <button id="nav-prev" type="button" class="kxed-calendar-nav" data-kxed-range-nav="-1">Prev</button>
          <span id="rp-title" class="kxed-calendar-title" data-kxed-range-title>Apr 2026</span>
          <button id="nav-next" type="button" class="kxed-calendar-nav" data-kxed-range-nav="1">Next</button>
        </div>
        <table class="kxed-calendar-grid"><tbody data-kxed-range-body></tbody></table>
      </div>
    </div>`
  await within(body, async (page) => {
    await page.click('#rp-open')
    // Populate April 2026 cells via next then prev
    await page.click('#nav-next')
    await page.click('#nav-prev')
    await page.waitForFunction(() => document.querySelector('button[data-kxed-range-date="2026-04-30"]') !== null)

    // ArrowRight on last day of April crosses into May 1
    await page.focus('button[data-kxed-range-date="2026-04-30"]')
    await page.keyboard.press('ArrowRight')
    assert.equal(await page.textContent('#rp-title'), 'May 2026')
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date')), '2026-05-01')

    // ArrowLeft on May 1 crosses back to April 30
    await page.keyboard.press('ArrowLeft')
    assert.equal(await page.textContent('#rp-title'), 'Apr 2026')
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date')), '2026-04-30')

    // PageDown jumps to May preserving day index (clamped)
    await page.keyboard.press('PageDown')
    assert.equal(await page.textContent('#rp-title'), 'May 2026')
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date')), '2026-05-30')

    // PageUp jumps back to April
    await page.keyboard.press('PageUp')
    assert.equal(await page.textContent('#rp-title'), 'Apr 2026')
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-kxed-range-date')), '2026-04-30')
  })
})

test('narrow sidebar drawer integrates with modalStack so Escape closes nested modal before sidebar', async () => {
  const body = `
    <div id="panel" class="kxed-panel" data-kxed-layout="side" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true" x-data="kxedSidebar()" x-on:keydown.escape="close()" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
      <div class="kxed-panel-backdrop" x-cloak x-show="narrow && sidebar" x-on:click="close()"></div>
      <aside id="kxed-panel-sidebar" class="kxed-panel-sidebar" x-ref="sidebar">
        <a id="nav-link" href="#x">Item</a>
        <div id="nested-modal" x-data="kxedDisclosure({open:false, trigger:'open-modal', panel:'modal-panel'})" x-on:keydown.escape.window="escape($event)">
          <button id="open-modal" type="button" x-ref="open-modal" x-on:click="open = true">Open Modal</button>
          <div id="modal-panel" class="kxed-modal" role="dialog" aria-modal="true" x-ref="modal-panel" x-show="open" x-cloak>
            <button id="modal-ok" type="button" x-on:click="close()">OK</button>
          </div>
        </div>
      </aside>
      <div class="kxed-panel-main"><header class="kxed-panel-topbar"><button id="toggle" type="button" class="kxed-panel-toggle" x-ref="toggle" x-on:click="toggle()">Toggle</button></header></div>
    </div>`
  await within(
    body,
    async (page) => {
      await page.waitForFunction(() => document.getElementById('panel').dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await page.waitForFunction(() => document.getElementById('panel').dataset.kxedDrawer === 'open')

      // Open nested modal from inside narrow sidebar
      await page.click('#open-modal')
      await page.waitForFunction(() => document.getElementById('modal-panel').getClientRects().length > 0)

      // First Escape closes only the nested modal, sidebar remains open
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.getElementById('modal-panel').getClientRects().length === 0)
      assert.equal(await page.evaluate(() => document.getElementById('panel').dataset.kxedDrawer), 'open')

      // Second Escape closes the sidebar drawer
      await page.focus('#nav-link')
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.getElementById('panel').dataset.kxedDrawer === 'closed')
    },
    { viewport: { width: 390, height: 844 } },
  )
})
