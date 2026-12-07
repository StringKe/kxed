import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, reaches } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const asset = (path) => readFileSync(fileURLToPath(new URL(path, import.meta.url)), 'utf8')
const STYLES = `<style>
  html,body{margin:0;padding:0;box-sizing:border-box}
  [x-cloak]{display:none!important}
  ${asset('../../assets/tokens.css')}
  ${asset('../../assets/livecell.css')}
  ${asset('../../assets/motion.css')}
  ${asset('../../assets/layout.css')}
  ${asset('../../assets/actions.css')}
  ${asset('../../assets/panel.css')}
  ${asset('../../assets/panel-layouts.css')}
  ${asset('../../assets/resource.css')}
  ${asset('../../assets/tables.css')}
  ${asset('../../assets/table-view.css')}
  ${asset('../../assets/pagination.css')}
  ${asset('../../assets/pickers.css')}
  ${asset('../../assets/select-dropdown.css')}
  ${asset('../../assets/color-input.css')}
  ${asset('../../assets/filter-layout.css')}
  ${asset('../../assets/overlay.css')}
  ${asset('../../assets/menu.css')}
  ${asset('../../assets/admin.css')}
  ${asset('../../assets/fly-polish.css')}
  ${asset('../../assets/fly-enhancements.css')}
</style>`

async function within(body, run, options = {}) {
  const opened = await openPage(browser, body, { head: STYLES, ...options })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('real 25-row Fly list page scrolled to bottom flips pagination dropdown upward without transient scrollHeight growth', async () => {
  const rows = Array.from({ length: 28 }, (_, idx) => `<tr class="kxed-table-row"><td class="kxed-table-cell">${idx + 1}</td><td class="kxed-table-cell">AI Reading Record ${idx + 1}</td><td class="kxed-table-cell">Completed</td></tr>`).join('')
  const options = ['10 条/页', '25 条/页', '50 条/页', '100 条/页']
    .map((label, idx) => `<button id="fly-opt-${idx}" type="button" class="kxed-picker-option kxed-select-option" role="option" aria-selected="${idx === 1}" data-kxed-value="${[10, 25, 50, 100][idx]}" data-kxed-label="${label}" x-on:click="open = false">${label}</button>`)
    .join('')
  const body = `
    <div class="kxed-fly">
      <div class="kxed-panel" data-kxed-sidebar="open" data-kxed-layout="side">
        <aside class="kxed-panel-sidebar"><div>Sidebar</div></aside>
        <div class="kxed-panel-main">
          <header class="kxed-panel-topbar"><div>Topbar</div></header>
          <main class="kxed-panel-content">
            <div class="kxed-panel-content-inner">
              <div class="kxed-resource-page">
                <div class="kxed-resource-page-header"><h1 class="kxed-resource-page-heading">AI Readings</h1></div>
                <div class="kxed-resource-page-body">
                  <div class="kxed-table-wrap">
                    <div class="kxed-table-scroll" data-overflow="auto">
                      <table class="kxed-table">
                        <thead class="kxed-table-head"><tr><th class="kxed-table-header-cell">ID</th><th class="kxed-table-header-cell">Title</th><th class="kxed-table-header-cell">Status</th></tr></thead>
                        <tbody class="kxed-table-body">${rows}</tbody>
                      </table>
                    </div>
                    <nav class="kxed-pagination kxed-table-pagination" data-kxed-size="sm">
                      <span class="kxed-pagination-total">第 1-25 条，共 100 条</span>
                      <ul class="kxed-pagination-list"><li><a class="kxed-pagination-item" aria-current="page" href="#">1</a></li></ul>
                      <div class="kxed-pagination-size">
                        <div id="fly-page-size" class="kxed-select-panel kxed-picker-root kxed-select-compact" data-livecell-custom-select data-kxed-size="sm" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
                          <input type="hidden" data-kxed-select-input value="25">
                          <button id="fly-size-trigger" type="button" class="kxed-input kxed-select-trigger kxed-pagination-select" role="combobox" aria-haspopup="listbox" aria-expanded="false" x-bind:aria-expanded="open" x-on:click="open = !open"><span class="kxed-select-trigger-text" data-kxed-select-label>25 条/页</span></button>
                          <div id="fly-size-popup" class="kxed-select-dropdown" x-show="open" x-cloak x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">
                            <div class="kxed-picker-list" role="listbox">${options}</div>
                          </div>
                        </div>
                      </div>
                    </nav>
                  </div>
                </div>
              </div>
            </div>
          </main>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight))
      await nextFrame(page)
      const beforeScrollHeight = await page.evaluate(() => document.documentElement.scrollHeight)
      await page.evaluate(() => {
        window.__maxScrollHeight = document.documentElement.scrollHeight
        const mo = new MutationObserver(() => {
          const h = document.documentElement.scrollHeight
          if (h > window.__maxScrollHeight) window.__maxScrollHeight = h
        })
        mo.observe(document.getElementById('fly-size-popup'), { attributes: true })
        window.__stopMo = () => mo.disconnect()
      })

      await page.click('#fly-size-trigger')
      await reaches(page, '#fly-size-popup', true)
      await page.waitForFunction(() => document.getElementById('fly-size-popup').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)

      const metrics = await page.evaluate(() => {
        window.__stopMo?.()
        const trigger = document.getElementById('fly-size-trigger').getBoundingClientRect()
        const panel = document.getElementById('fly-size-popup')
        const panelRect = panel.getBoundingClientRect()
        return {
          maxScrollHeight: window.__maxScrollHeight,
          scrollHeight: document.documentElement.scrollHeight,
          placement: panel.getAttribute('data-kxed-placement'),
          floating: panel.getAttribute('data-kxed-floating'),
          trigger,
          panelRect,
        }
      })

      assert.equal(metrics.floating, 'true')
      assert.equal(metrics.placement, 'top')
      assert.ok(metrics.panelRect.bottom <= metrics.trigger.top + 2, `expected panel bottom ${metrics.panelRect.bottom} <= trigger top ${metrics.trigger.top} + 2`)
      assert.ok(metrics.panelRect.top >= 0, `expected panel top ${metrics.panelRect.top} >= 0`)
      assert.equal(metrics.scrollHeight, beforeScrollHeight)
      assert.equal(metrics.maxScrollHeight, beforeScrollHeight, 'dropdown must not even transiently expand scrollHeight on first frame')
    },
    { viewport: { width: 1280, height: 720 } },
  )
})

test('floating dropdown inside .kxed-widgets and transformed ancestor compensates fixed containing block', async () => {
  const options = ['10 条/页', '25 条/页', '50 条/页', '100 条/页'].map((label, idx) => `<button type="button" class="kxed-picker-option kxed-select-option" role="option" data-kxed-value="${idx}">${label}</button>`).join('')
  const body = `
    <div style="height:260px"></div>
    <div id="transformed-host" class="kxed-widgets" style="transform:translateZ(0);margin:0 40px;padding:260px 24px 20px;border:2px solid #999">
      <div class="kxed-widget">
        <div class="kxed-pagination-size">
          <div id="t-sel" class="kxed-select-panel kxed-picker-root kxed-select-compact" data-livecell-custom-select x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
            <button id="t-trigger" type="button" class="kxed-input kxed-select-trigger kxed-pagination-select" role="combobox" x-on:click="open = !open"><span>25 条/页</span></button>
            <div id="t-popup" class="kxed-select-dropdown" x-show="open" x-cloak><div class="kxed-picker-list" role="listbox">${options}</div></div>
          </div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.click('#t-trigger')
      await reaches(page, '#t-popup', true)
      await page.waitForFunction(() => document.getElementById('t-popup').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)
      const metrics = await page.evaluate(() => ({
        trigger: document.getElementById('t-trigger').getBoundingClientRect(),
        panel: document.getElementById('t-popup').getBoundingClientRect(),
      }))
      assert.ok(metrics.panel.bottom <= metrics.trigger.top + 2 && metrics.panel.bottom >= metrics.trigger.top - 10, `expected panel bottom ${metrics.panel.bottom} near trigger top ${metrics.trigger.top}`)
      assert.ok(Math.abs(metrics.panel.left - metrics.trigger.left) <= 2, `expected panel left ${metrics.panel.left} near trigger left ${metrics.trigger.left}`)
    },
    { viewport: { width: 960, height: 600 } },
  )
})

test('color picker popup does not stretch to 100vw when floating fixed', async () => {
  const body = `
    <div style="padding:24px">
      <div id="cp" class="kxed-picker-root" style="width:120px" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
        <button id="cp-trigger" type="button" class="kxed-input kxed-color-swatch-trigger" x-on:click="open = !open">Color</button>
        <div id="cp-popup" class="kxed-picker-popup kxed-color-popover" style="width:240px" x-show="open" x-cloak><div>Palette</div></div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.click('#cp-trigger')
      await reaches(page, '#cp-popup', true)
      await page.waitForFunction(() => document.getElementById('cp-popup').getAttribute('data-kxed-floating') === 'true')
      await nextFrame(page)
      const width = await page.evaluate(() => document.getElementById('cp-popup').getBoundingClientRect().width)
      assert.ok(width <= 260, `color popover stretched to ${width}px`)
    },
    { viewport: { width: 960, height: 600 } },
  )
})

test('bottom light-filter disclosure panel flips upward without growing document scrollHeight', async () => {
  const body = `
    <div style="height:540px"></div>
    <div class="kxed-light-filter" style="padding:8px 16px">
      <div class="kxed-light-filter-item" x-data="kxedDisclosure({trigger:'kxedLightTrigger', panel:'kxedLightPanel'})" x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
        <button id="lf-trigger" type="button" class="kxed-light-filter-trigger" x-ref="kxedLightTrigger" x-on:click="toggle('first')">状态</button>
        <div id="lf-panel" class="kxed-light-filter-panel" role="dialog" tabindex="-1" x-ref="kxedLightPanel" x-show="open" x-cloak x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">
          <div style="height:120px">Filter controls</div>
          <div class="kxed-light-filter-footer"><button type="button">Apply</button></div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      const beforeScrollHeight = await page.evaluate(() => document.documentElement.scrollHeight)
      await page.click('#lf-trigger')
      await reaches(page, '#lf-panel', true)
      await page.waitForFunction(() => document.getElementById('lf-panel').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)
      const metrics = await page.evaluate(() => ({
        scrollHeight: document.documentElement.scrollHeight,
        trigger: document.getElementById('lf-trigger').getBoundingClientRect(),
        panel: document.getElementById('lf-panel').getBoundingClientRect(),
      }))
      assert.ok(metrics.panel.bottom <= metrics.trigger.top + 2)
      assert.ok(metrics.panel.top >= 0)
      assert.equal(metrics.scrollHeight, beforeScrollHeight)
    },
    { viewport: { width: 960, height: 600 } },
  )
})

test('dynamic option growth triggers ResizeObserver and flips dropdown upward automatically', async () => {
  const body = `
    <div style="height:460px"></div>
    <div style="padding:8px 16px">
      <div id="dyn-sel" class="kxed-select-panel kxed-picker-root" style="width:200px" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
        <button id="dyn-trigger" type="button" class="kxed-input kxed-select-trigger" role="combobox" x-on:click="open = !open">Dynamic</button>
        <div id="dyn-popup" class="kxed-select-dropdown" x-show="open" x-cloak>
          <div id="dyn-list" class="kxed-picker-list" role="listbox"><button type="button" class="kxed-picker-option kxed-select-option" role="option">Item 1</button></div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.click('#dyn-trigger')
      await reaches(page, '#dyn-popup', true)
      await page.waitForFunction(() => document.getElementById('dyn-popup').getAttribute('data-kxed-placement') === 'bottom')

      await page.evaluate(() => {
        const list = document.getElementById('dyn-list')
        for (let i = 2; i <= 10; i += 1) {
          const btn = document.createElement('button')
          btn.type = 'button'
          btn.className = 'kxed-picker-option kxed-select-option'
          btn.setAttribute('role', 'option')
          btn.textContent = `Item ${i}`
          list.appendChild(btn)
        }
      })
      await page.waitForFunction(() => document.getElementById('dyn-popup').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)
      const metrics = await page.evaluate(() => ({
        trigger: document.getElementById('dyn-trigger').getBoundingClientRect(),
        panel: document.getElementById('dyn-popup').getBoundingClientRect(),
      }))
      assert.ok(metrics.panel.bottom <= metrics.trigger.top + 2)
      assert.ok(metrics.panel.top >= 0)
    },
    { viewport: { width: 960, height: 600 } },
  )
})
