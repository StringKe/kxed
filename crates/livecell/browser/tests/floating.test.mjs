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
  ${asset('../../assets/tokens-components.css')}
  ${asset('../../assets/motion.css')}
  ${asset('../../assets/actions.css')}
  ${asset('../../assets/pickers.css')}
  ${asset('../../assets/select-dropdown.css')}
  ${asset('../../assets/menu.css')}
  ${asset('../../assets/table-view.css')}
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

// 一个向下展开的说明面板：触发键与面板尺寸按参数摆放，聚焦后量面板实际落点。
async function placeBelow({ viewport, trigger, panel }) {
  const body = `
    <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" style="position:absolute;left:${trigger.left}px;top:${trigger.top}px">
      <button id="trigger" type="button" style="width:${trigger.width}px;height:${trigger.height}px;padding:0;border:0">t</button>
      <span id="panel" class="kxed-tooltip-panel" data-placement="bottom" role="tooltip" hidden="" style="width:${panel.width}px;height:${panel.height}px;padding:0;border:0">p</span>
    </div>`
  let result
  await within(
    body,
    async (page) => {
      await page.focus('#trigger')
      await page.waitForFunction(() => document.getElementById('panel').hasAttribute('data-kxed-placement'))
      result = await page.evaluate(() => {
        const el = document.getElementById('panel')
        const box = el.getBoundingClientRect()
        return { placement: el.getAttribute('data-kxed-placement'), align: el.getAttribute('data-kxed-align'), left: Math.round(box.left), top: Math.round(box.top), bottom: Math.round(box.bottom), maxHeight: el.style.maxHeight, overflowY: el.style.overflowY }
      })
    },
    { viewport },
  )
  return result
}

// 关闭后逐帧采样：面板还看得见时浮层定位必须保留，面板隐藏后才被清理。
async function sampleClose(leave) {
  const body = `
    <div style="padding:80px 16px">
      <div id="pick" class="kxed-select-panel kxed-picker-root" data-livecell-custom-select x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
        <input type="hidden" data-kxed-select-input value="1">
        <button id="pick-trigger" type="button" class="kxed-input kxed-select-trigger" role="combobox" x-on:click="open = !open"><span data-kxed-select-label>a</span></button>
        <div id="pick-popup" class="kxed-select-dropdown" x-show="open" x-cloak x-transition:enter="kxed-motion-slide-enter" ${leave ? 'x-transition:leave="kxed-motion-slide-leave"' : ''}>
          <div class="kxed-picker-list" role="listbox"><button type="button" class="kxed-picker-option kxed-select-option" role="option" data-kxed-value="1" data-kxed-label="a">a</button></div>
        </div>
      </div>
    </div>`
  let samples
  await within(body, async (page) => {
    await page.click('#pick-trigger')
    await reaches(page, '#pick-popup', true)
    await page.waitForFunction(() => document.getElementById('pick-popup').getAttribute('data-kxed-floating') === 'true')
    await page.evaluate(() =>
      Promise.all(
        document
          .getElementById('pick-popup')
          .getAnimations()
          .map((a) => a.finished),
      ),
    )
    // 采样器要在按键之前开始逐帧记录，才能看到关闭过程中每一帧的状态。
    await page.evaluate(() => {
      const panel = document.getElementById('pick-popup')
      const out = []
      window.__closeSamples = out
      const tick = () => {
        out.push({ floating: panel.hasAttribute('data-kxed-floating'), hidden: panel.getClientRects().length === 0 })
        if (panel.hasAttribute('data-kxed-floating')) requestAnimationFrame(tick)
      }
      tick()
    })
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => window.__closeSamples.at(-1).floating === false)
    samples = await page.evaluate(() => window.__closeSamples)
  })
  return samples
}

for (const leave of [true, false]) {
  test(`floating styles stay while the panel is visible and are cleared once it is hidden (leave transition: ${leave})`, async () => {
    const samples = await sampleClose(leave)
    assert.ok(
      samples.every((s) => s.floating || s.hidden),
      `cleared while still visible: ${JSON.stringify(samples)}`,
    )
    assert.deepEqual(samples.at(-1), { floating: false, hidden: true })
  })
}

test('bottom panel flips upward with end alignment near the bottom-right corner, stays below with start alignment when it fits, and clamps height with a scrollbar', async () => {
  const flipped = await placeBelow({ viewport: { width: 800, height: 600 }, trigger: { left: 620, top: 540, width: 80, height: 32 }, panel: { width: 220, height: 180 } })
  assert.equal(flipped.placement, 'top')
  assert.equal(flipped.align, 'end')
  assert.equal(flipped.left, 700 - 220)
  assert.equal(flipped.bottom, 540 - 4)
  assert.equal(flipped.overflowY, '')

  const below = await placeBelow({ viewport: { width: 800, height: 600 }, trigger: { left: 24, top: 40, width: 200, height: 32 }, panel: { width: 200, height: 160 } })
  assert.equal(below.placement, 'bottom')
  assert.equal(below.align, null)
  assert.equal(below.left, 24)
  assert.equal(below.top, 76)
  assert.equal(below.overflowY, '')

  const clamped = await placeBelow({ viewport: { width: 320, height: 300 }, trigger: { left: 2, top: 140, width: 58, height: 32 }, panel: { width: 240, height: 500 } })
  assert.equal(clamped.placement, 'top')
  assert.equal(clamped.maxHeight, '128px')
  assert.equal(clamped.overflowY, 'auto')
  assert.equal(clamped.left, 8)
})

test('bottom pagination size picker flips upward without growing document scrollHeight and cleans up on close', async () => {
  const options = ['10 条/页', '25 条/页', '50 条/页', '100 条/页'].map((label, idx) => `<button id="opt-${idx}" type="button" class="kxed-picker-option kxed-select-option" role="option" aria-selected="${idx === 1}" data-kxed-value="${idx}" data-kxed-label="${label}">${label}</button>`).join('')
  const body = `
    <div style="height:540px"></div>
    <div style="display:flex;justify-content:flex-end;padding:8px 16px">
      <div class="kxed-pagination-size">
        <div id="page-size" class="kxed-select-panel kxed-picker-root kxed-select-compact" data-livecell-custom-select x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
          <input type="hidden" data-kxed-select-input value="1">
          <button id="size-trigger" type="button" class="kxed-input kxed-select-trigger kxed-pagination-select" role="combobox" x-on:click="open = !open"><span data-kxed-select-label>25 条/页</span></button>
          <div id="size-popup" class="kxed-select-dropdown" x-show="open" x-cloak x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">
            <div class="kxed-picker-list" role="listbox">${options}</div>
          </div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      const beforeScrollHeight = await page.evaluate(() => document.documentElement.scrollHeight)
      await page.click('#size-trigger')
      await reaches(page, '#size-popup', true)
      await page.waitForFunction(() => document.getElementById('size-popup').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)

      const metrics = await page.evaluate(() => {
        const trigger = document.getElementById('size-trigger').getBoundingClientRect()
        const panel = document.getElementById('size-popup')
        const panelRect = panel.getBoundingClientRect()
        const style = getComputedStyle(panel)
        const optRects = Array.from(panel.querySelectorAll('[role="option"]')).map((el) => {
          const r = el.getBoundingClientRect()
          return { top: r.top, bottom: r.bottom }
        })
        return {
          scrollHeight: document.documentElement.scrollHeight,
          position: style.position,
          placement: panel.getAttribute('data-kxed-placement'),
          floating: panel.getAttribute('data-kxed-floating'),
          trigger,
          panelRect,
          viewportHeight: window.innerHeight,
          optRects,
        }
      })

      assert.equal(metrics.position, 'fixed')
      assert.equal(metrics.placement, 'top')
      assert.equal(metrics.floating, 'true')
      assert.ok(metrics.panelRect.bottom <= metrics.trigger.top + 2, `expected panel bottom ${metrics.panelRect.bottom} <= trigger top ${metrics.trigger.top} + 2`)
      assert.ok(metrics.panelRect.top >= 0, `expected panel top ${metrics.panelRect.top} >= 0`)
      assert.equal(metrics.scrollHeight, beforeScrollHeight, 'opening pagination dropdown must not grow document scrollHeight')
      for (const opt of metrics.optRects) {
        assert.ok(opt.top >= 0 && opt.bottom <= metrics.viewportHeight, `option clipped: ${JSON.stringify(opt)}`)
      }

      await page.keyboard.press('Escape')
      await reaches(page, '#size-popup', false)
      await page.waitForFunction(() => !document.getElementById('size-popup').hasAttribute('data-kxed-floating'))
      const cleaned = await page.evaluate(() => {
        const panel = document.getElementById('size-popup')
        return {
          position: panel.style.position,
          top: panel.style.top,
          bottom: panel.style.bottom,
          left: panel.style.left,
          placement: panel.getAttribute('data-kxed-placement'),
          floating: panel.getAttribute('data-kxed-floating'),
        }
      })
      assert.deepEqual(cleaned, { position: '', top: '', bottom: '', left: '', placement: null, floating: null })
    },
    { viewport: { width: 960, height: 600 } },
  )
})

test('table row More menu inside scrolled .kxed-table-scroll escapes overflow, flips upward and stays in viewport', async () => {
  const fillerRows = Array.from({ length: 8 }, (_, idx) => `<tr class="kxed-table-row"><td class="kxed-table-cell">Row ${idx + 1}</td><td class="kxed-table-cell">-</td></tr>`).join('')
  const menuItems = ['查看详情', '编辑记录', '复制链接', '归档任务', '删除'].map((label, idx) => `<div class="kxed-menu-row" role="none"><button id="mi-${idx}" type="button" class="kxed-menu-item" role="menuitem">${label}</button></div>`).join('')
  const body = `
    <div style="height:330px"></div>
    <div id="table-scroll" class="kxed-table-scroll" data-overflow="auto" style="max-height:240px;margin:0 16px;border:1px solid #ccc">
      <table class="kxed-table" style="width:100%">
        <tbody class="kxed-table-body">
          ${fillerRows}
          <tr class="kxed-table-row">
            <td class="kxed-table-cell">Last Row</td>
            <td class="kxed-table-cell" style="text-align:right">
              <div id="row-menu" class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger:'kxedMenuTrigger', panel:'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
                <button id="row-more" type="button" class="kxed-menu-trigger" x-ref="kxedMenuTrigger" x-on:click="toggle()">更多</button>
                <div id="row-menu-panel" class="kxed-menu-panel" data-placement="bottom-end" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">
                  ${menuItems}
                </div>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>`

  await within(
    body,
    async (page) => {
      await page.evaluate(() => {
        const scroller = document.getElementById('table-scroll')
        scroller.scrollTop = scroller.scrollHeight
      })
      const beforeScrollHeight = await page.evaluate(() => document.documentElement.scrollHeight)
      await page.click('#row-more')
      await reaches(page, '#row-menu-panel', true)
      await page.waitForFunction(() => document.getElementById('row-menu-panel').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)

      const metrics = await page.evaluate(() => {
        const trigger = document.getElementById('row-more').getBoundingClientRect()
        const panel = document.getElementById('row-menu-panel')
        const panelRect = panel.getBoundingClientRect()
        const scrollRect = document.getElementById('table-scroll').getBoundingClientRect()
        const items = Array.from(panel.querySelectorAll('[role="menuitem"]')).map((el) => {
          const r = el.getBoundingClientRect()
          return { top: r.top, bottom: r.bottom, left: r.left, right: r.right }
        })
        return {
          scrollHeight: document.documentElement.scrollHeight,
          position: getComputedStyle(panel).position,
          placement: panel.getAttribute('data-kxed-placement'),
          trigger,
          panelRect,
          scrollRect,
          items,
          vw: window.innerWidth,
          vh: window.innerHeight,
        }
      })

      assert.equal(metrics.position, 'fixed')
      assert.equal(metrics.placement, 'top')
      assert.ok(metrics.panelRect.bottom <= metrics.trigger.top + 2)
      assert.ok(metrics.panelRect.top >= 0)
      assert.equal(metrics.scrollHeight, beforeScrollHeight)
      for (const item of metrics.items) {
        assert.ok(item.top >= 0 && item.bottom <= metrics.vh && item.left >= 0 && item.right <= metrics.vw, `menu item clipped: ${JSON.stringify(item)}`)
      }

      await page.keyboard.press('Escape')
      await reaches(page, '#row-menu-panel', false)
      await page.waitForFunction(() => !document.getElementById('row-menu-panel').hasAttribute('data-kxed-floating'))
    },
    { viewport: { width: 960, height: 600 } },
  )
})

test('top Select opens downward and follows scroll while bottom Select flips upward', async () => {
  const makeOptions = (prefix) => Array.from({ length: 6 }, (_, i) => `<button type="button" class="kxed-picker-option kxed-select-option" role="option" data-kxed-value="${i}">${prefix} ${i + 1}</button>`).join('')
  const body = `
    <div style="padding:16px">
      <div id="top-sel" class="kxed-select-panel kxed-picker-root" style="width:240px" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
        <button id="top-trigger" type="button" class="kxed-input kxed-select-trigger" role="combobox" x-on:click="open = !open">Top Select</button>
        <div id="top-panel" class="kxed-select-dropdown" x-show="open" x-cloak><div class="kxed-picker-list" role="listbox">${makeOptions('Top')}</div></div>
      </div>
    </div>
    <div style="height:460px"></div>
    <div style="padding:16px">
      <div id="bot-sel" class="kxed-select-panel kxed-picker-root" style="width:240px" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open = false">
        <button id="bot-trigger" type="button" class="kxed-input kxed-select-trigger" role="combobox" x-on:click="open = !open">Bottom Select</button>
        <div id="bot-panel" class="kxed-select-dropdown" x-show="open" x-cloak><div class="kxed-picker-list" role="listbox">${makeOptions('Bottom')}</div></div>
      </div>
    </div>
    <div style="height:200px"></div>`

  await within(
    body,
    async (page) => {
      await page.click('#top-trigger')
      await reaches(page, '#top-panel', true)
      await page.waitForFunction(() => document.getElementById('top-panel').getAttribute('data-kxed-placement') === 'bottom')
      const topMetrics = await page.evaluate(() => ({
        trigger: document.getElementById('top-trigger').getBoundingClientRect(),
        panel: document.getElementById('top-panel').getBoundingClientRect(),
        placement: document.getElementById('top-panel').getAttribute('data-kxed-placement'),
      }))
      assert.equal(topMetrics.placement, 'bottom')
      assert.ok(topMetrics.panel.top >= topMetrics.trigger.bottom - 2)

      // 滚动后浮层跟随触发器更新位置。
      await page.evaluate(() => window.scrollTo(0, 60))
      await nextFrame(page)
      const afterScroll = await page.evaluate(() => ({
        trigger: document.getElementById('top-trigger').getBoundingClientRect(),
        panel: document.getElementById('top-panel').getBoundingClientRect(),
      }))
      assert.ok(Math.abs(afterScroll.panel.top - (afterScroll.trigger.bottom + 4)) <= 2)

      await page.keyboard.press('Escape')
      await reaches(page, '#top-panel', false)

      await page.evaluate(() => window.scrollTo(0, 0))
      await nextFrame(page)
      await page.click('#bot-trigger')
      await reaches(page, '#bot-panel', true)
      await page.waitForFunction(() => document.getElementById('bot-panel').getAttribute('data-kxed-placement') === 'top')
      const botMetrics = await page.evaluate(() => ({
        trigger: document.getElementById('bot-trigger').getBoundingClientRect(),
        panel: document.getElementById('bot-panel').getBoundingClientRect(),
        placement: document.getElementById('bot-panel').getAttribute('data-kxed-placement'),
      }))
      assert.equal(botMetrics.placement, 'top')
      assert.ok(botMetrics.panel.bottom <= botMetrics.trigger.top + 2)
      assert.ok(botMetrics.panel.top >= 0)
    },
    { viewport: { width: 960, height: 600 } },
  )
})
