import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, nextFrame, openPage, type OpenPageOptions } from '#tests/real-browser'

type ProbeWindow = typeof window & { __closeSamples: { floating: boolean; hidden: boolean }[] }

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')
const STYLES = `<style>
  html,body{margin:0;padding:0;box-sizing:border-box}
  [x-cloak]{display:none!important}
  ${asset('tokens.css')}
  ${asset('tokens-components.css')}
  ${asset('motion.css')}
  ${asset('actions.css')}
  ${asset('pickers.css')}
  ${asset('select-dropdown.css')}
  ${asset('menu.css')}
  ${asset('table-view.css')}
</style>`

async function within(body: string, run: (page: Page) => Promise<void>, options: OpenPageOptions = {}) {
  const opened = await openPage(browser, body, { head: STYLES, ...options })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

// 一个向下展开的说明面板：触发键与面板尺寸按参数摆放，聚焦后量面板实际落点。
async function placeBelow({ viewport, trigger, panel }: { viewport: ViewportSize; trigger: { left: number; top: number; width: number; height: number }; panel: ViewportSize }) {
  const body = `
    <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" style="position:absolute;left:${trigger.left}px;top:${trigger.top}px">
      <button id="trigger" type="button" style="width:${trigger.width}px;height:${trigger.height}px;padding:0;border:0">t</button>
      <span id="panel" class="kxed-tooltip-panel" data-placement="bottom" role="tooltip" hidden="" style="width:${panel.width}px;height:${panel.height}px;padding:0;border:0">p</span>
    </div>`
  let result: { placement: string | null; align: string | null; left: number; top: number; bottom: number; maxHeight: string; overflowY: string } | undefined
  await within(
    body,
    async (page) => {
      await page.focus('#trigger')
      await page.waitForFunction(() => window.element('#panel').hasAttribute('data-kxed-placement'))
      result = await page.evaluate(() => {
        const el = window.element('#panel')
        const box = el.getBoundingClientRect()
        return { placement: el.getAttribute('data-kxed-placement'), align: el.getAttribute('data-kxed-align'), left: Math.round(box.left), top: Math.round(box.top), bottom: Math.round(box.bottom), maxHeight: el.style.maxHeight, overflowY: el.style.overflowY }
      })
    },
    { viewport },
  )
  return defined(result, '面板落点')
}

// 关闭后逐帧采样：面板还看得见时浮层定位必须保留，面板隐藏后才被清理。
async function sampleClose(leave: boolean) {
  const body = `
    <div style="padding:80px 16px">
      <div id="pick" class="kxed-select-panel kxed-picker-root" data-livecell-custom-select x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
        <input type="hidden" data-kxed-select-input value="1">
        <button id="pick-trigger" type="button" class="kxed-input kxed-select-trigger" role="combobox" x-on:click="toggle()"><span data-kxed-select-label>a</span></button>
        <div id="pick-popup" class="kxed-select-dropdown" x-show="open" x-cloak x-transition:enter="kxed-motion-pop-enter" ${leave ? 'x-transition:leave="kxed-motion-pop-leave"' : ''}>
          <div class="kxed-picker-list" role="listbox"><button type="button" class="kxed-picker-option kxed-select-option" role="option" data-kxed-value="1" data-kxed-label="a">a</button></div>
        </div>
      </div>
    </div>`
  let samples: ProbeWindow['__closeSamples'] = []
  await within(body, async (page) => {
    await page.click('#pick-trigger')
    await expectReached(page, '#pick-popup', true)
    await page.waitForFunction(() => window.element('#pick-popup').getAttribute('data-kxed-floating') === 'true')
    await page.evaluate(() =>
      Promise.all(
        window
          .element('#pick-popup')
          .getAnimations()
          .map((a) => a.finished),
      ),
    )
    // 采样器要在按键之前开始逐帧记录，才能看到关闭过程中每一帧的状态。
    await page.evaluate(() => {
      const panel = window.element('#pick-popup')
      const out: ProbeWindow['__closeSamples'] = []
      ;(window as ProbeWindow).__closeSamples = out
      const tick = () => {
        out.push({ floating: panel.hasAttribute('data-kxed-floating'), hidden: panel.getClientRects().length === 0 })
        if (panel.hasAttribute('data-kxed-floating')) requestAnimationFrame(tick)
      }
      tick()
    })
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => (window as ProbeWindow).__closeSamples.at(-1)?.floating === false)
    samples = await page.evaluate(() => (window as ProbeWindow).__closeSamples)
  })
  return samples
}

for (const leave of [true, false]) {
  it(`面板可见期间保留浮层样式，隐藏后清除（离开过渡：${leave}）`, async () => {
    const samples = await sampleClose(leave)
    expect(
      samples.every((s) => s.floating || s.hidden),
      `面板还可见时样式就被清掉：${JSON.stringify(samples)}`,
    ).toBeTruthy()
    expect(samples.at(-1)).toStrictEqual({ floating: false, hidden: true })
  })
}

it('下方面板靠近右下角时向上翻并按 end 对齐，放得下时留在下方按 start 对齐，放不下时限高出滚动条', async () => {
  const flipped = await placeBelow({ viewport: { width: 800, height: 600 }, trigger: { left: 620, top: 540, width: 80, height: 32 }, panel: { width: 220, height: 180 } })
  expect(flipped.placement).toBe('top')
  expect(flipped.align).toBe('end')
  expect(flipped.left).toBe(700 - 220)
  expect(flipped.bottom).toBe(540 - 5)
  expect(flipped.overflowY).toBe('')

  const below = await placeBelow({ viewport: { width: 800, height: 600 }, trigger: { left: 24, top: 40, width: 200, height: 32 }, panel: { width: 200, height: 160 } })
  expect(below.placement).toBe('bottom')
  expect(below.align).toBe(null)
  expect(below.left).toBe(24)
  expect(below.top).toBe(77)
  expect(below.overflowY).toBe('')

  const clamped = await placeBelow({ viewport: { width: 320, height: 300 }, trigger: { left: 2, top: 140, width: 58, height: 32 }, panel: { width: 240, height: 500 } })
  expect(clamped.placement).toBe('top')
  expect(clamped.maxHeight).toBe('127px')
  expect(clamped.overflowY).toBe('auto')
  expect(clamped.left).toBe(8)
})

it('底部的分页条数下拉向上翻开且不撑高文档 scrollHeight，关闭后清理浮层定位', async () => {
  const options = ['10 条/页', '25 条/页', '50 条/页', '100 条/页'].map((label, idx) => `<button id="opt-${idx}" type="button" class="kxed-picker-option kxed-select-option" role="option" aria-selected="${idx === 1}" data-kxed-value="${idx}" data-kxed-label="${label}">${label}</button>`).join('')
  const body = `
    <div style="height:540px"></div>
    <div style="display:flex;justify-content:flex-end;padding:8px 16px">
      <div class="kxed-pagination-size">
        <div id="page-size" class="kxed-select-panel kxed-picker-root kxed-select-compact" data-livecell-custom-select x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
          <input type="hidden" data-kxed-select-input value="1">
          <button id="size-trigger" type="button" class="kxed-input kxed-select-trigger kxed-pagination-select" role="combobox" x-on:click="toggle()"><span data-kxed-select-label>25 条/页</span></button>
          <div id="size-popup" class="kxed-select-dropdown" x-show="open" x-cloak x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave">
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
      await expectReached(page, '#size-popup', true)
      await page.waitForFunction(() => window.element('#size-popup').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)

      const metrics = await page.evaluate(() => {
        const trigger = window.element('#size-trigger').getBoundingClientRect()
        const panel = window.element('#size-popup')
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

      expect(metrics.position).toBe('fixed')
      expect(metrics.placement).toBe('top')
      expect(metrics.floating).toBe('true')
      expect(metrics.panelRect.bottom <= metrics.trigger.top + 2, `面板底边 ${metrics.panelRect.bottom} 应不超过触发键顶边 ${metrics.trigger.top} + 2`).toBeTruthy()
      expect(metrics.panelRect.top >= 0, `面板顶边 ${metrics.panelRect.top} 应不小于 0`).toBeTruthy()
      expect(metrics.scrollHeight, '打开分页下拉不得撑高文档 scrollHeight').toBe(beforeScrollHeight)
      for (const opt of metrics.optRects) {
        expect(opt.top >= 0 && opt.bottom <= metrics.viewportHeight, `选项被裁切：${JSON.stringify(opt)}`).toBeTruthy()
      }

      await page.keyboard.press('Escape')
      await expectReached(page, '#size-popup', false)
      await page.waitForFunction(() => !window.element('#size-popup').hasAttribute('data-kxed-floating'))
      const cleaned = await page.evaluate(() => {
        const panel = window.element('#size-popup')
        return {
          position: panel.style.position,
          top: panel.style.top,
          bottom: panel.style.bottom,
          left: panel.style.left,
          placement: panel.getAttribute('data-kxed-placement'),
          floating: panel.getAttribute('data-kxed-floating'),
        }
      })
      expect(cleaned).toStrictEqual({ position: '', top: '', bottom: '', left: '', placement: null, floating: null })
    },
    { viewport: { width: 960, height: 600 } },
  )
})

it('滚动过的 .kxed-table-scroll 里行「更多」菜单脱离 overflow 裁切，向上翻开且留在视口内', async () => {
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
                <div id="row-menu-panel" class="kxed-menu-panel" data-placement="bottom-end" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave">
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
        const scroller = window.element('#table-scroll')
        scroller.scrollTop = scroller.scrollHeight
      })
      const beforeScrollHeight = await page.evaluate(() => document.documentElement.scrollHeight)
      await page.click('#row-more')
      await expectReached(page, '#row-menu-panel', true)
      await page.waitForFunction(() => window.element('#row-menu-panel').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)

      const metrics = await page.evaluate(() => {
        const trigger = window.element('#row-more').getBoundingClientRect()
        const panel = window.element('#row-menu-panel')
        const panelRect = panel.getBoundingClientRect()
        const scrollRect = window.element('#table-scroll').getBoundingClientRect()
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

      expect(metrics.position).toBe('fixed')
      expect(metrics.placement).toBe('top')
      expect(metrics.panelRect.bottom <= metrics.trigger.top + 2).toBeTruthy()
      expect(metrics.panelRect.top >= 0).toBeTruthy()
      expect(metrics.scrollHeight).toBe(beforeScrollHeight)
      for (const item of metrics.items) {
        expect(item.top >= 0 && item.bottom <= metrics.vh && item.left >= 0 && item.right <= metrics.vw, `菜单项被裁切：${JSON.stringify(item)}`).toBeTruthy()
      }

      await page.keyboard.press('Escape')
      await expectReached(page, '#row-menu-panel', false)
      await page.waitForFunction(() => !window.element('#row-menu-panel').hasAttribute('data-kxed-floating'))
    },
    { viewport: { width: 960, height: 600 } },
  )
})

it('顶部 Select 向下展开并跟随滚动，底部 Select 向上翻开', async () => {
  const makeOptions = (prefix: string) => Array.from({ length: 6 }, (_, i) => `<button type="button" class="kxed-picker-option kxed-select-option" role="option" data-kxed-value="${i}">${prefix} ${i + 1}</button>`).join('')
  const body = `
    <div style="padding:16px">
      <div id="top-sel" class="kxed-select-panel kxed-picker-root" style="width:240px" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
        <button id="top-trigger" type="button" class="kxed-input kxed-select-trigger" role="combobox" x-on:click="toggle()">Top Select</button>
        <div id="top-panel" class="kxed-select-dropdown" x-show="open" x-cloak><div class="kxed-picker-list" role="listbox">${makeOptions('Top')}</div></div>
      </div>
    </div>
    <div style="height:460px"></div>
    <div style="padding:16px">
      <div id="bot-sel" class="kxed-select-panel kxed-picker-root" style="width:240px" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
        <button id="bot-trigger" type="button" class="kxed-input kxed-select-trigger" role="combobox" x-on:click="toggle()">Bottom Select</button>
        <div id="bot-panel" class="kxed-select-dropdown" x-show="open" x-cloak><div class="kxed-picker-list" role="listbox">${makeOptions('Bottom')}</div></div>
      </div>
    </div>
    <div style="height:200px"></div>`

  await within(
    body,
    async (page) => {
      for (const id of ['top', 'bot']) {
        await page.evaluate(() => window.scrollTo(0, 0))
        await nextFrame(page)
        await page.click(`#${id}-trigger`)
        await expectReached(page, `#${id}-panel`, true)
        for (const y of [0, 10, 5, 15, 0]) {
          await page.evaluate((y) => window.scrollTo(0, y), y)
          await nextFrame(page)
          await nextFrame(page)
          const metrics = await page.evaluate((id) => {
            const trigger = window.element(`#${id}-trigger`).getBoundingClientRect()
            const popup = window.element(`#${id}-panel`)
            const panel = popup.getBoundingClientRect()
            return { placement: popup.getAttribute('data-kxed-placement'), top: panel.top, bottom: panel.bottom, above: trigger.top - panel.bottom, below: panel.top - trigger.bottom }
          }, id)
          const upward = id === 'bot'
          const label = JSON.stringify({ id, y, metrics })
          expect(metrics.placement, label).toBe(upward ? 'top' : 'bottom')
          expect(metrics.top >= 0 && metrics.bottom <= 600, label).toBeTruthy()
          expect(Math.abs((upward ? metrics.above : metrics.below) - 8) <= 2, label).toBeTruthy()
        }
        await page.keyboard.press('Escape')
        await expectReached(page, `#${id}-panel`, false)
      }
    },
    { viewport: { width: 960, height: 600 } },
  )
})
