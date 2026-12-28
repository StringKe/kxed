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
  ${asset('../../../assets/tokens.css')}
  ${asset('../../../assets/tokens-components.css')}
  ${asset('../../../assets/motion.css')}
  ${asset('../../../assets/actions.css')}
  ${asset('../../../assets/panel.css')}
  ${asset('../../../assets/panel-topnav.css')}
  ${asset('../../../assets/table-tools.css')}
  ${asset('../../../assets/table-view.css')}
  ${asset('../../../assets/menu.css')}
  ${asset('../../../assets/overlay.css')}
  ${asset('../../../assets/app-switcher.css')}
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

// 一个说明面板：按参数摆放触发键、面板尺寸、期望方向与书写方向，聚焦后量面板实际落点。
async function placeTip({ trigger, panel, placement, dir = 'ltr' }) {
  const body = `
    <div dir="${dir}">
      <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" style="position:fixed;left:${trigger.left}px;top:${trigger.top}px">
        <button id="trigger" type="button" style="width:${trigger.width}px;height:${trigger.height}px;padding:0;border:0">t</button>
        <span id="panel" class="kxed-tooltip-panel" data-placement="${placement}" role="tooltip" hidden="" style="width:${panel.width}px;height:${panel.height}px;padding:0;border:0;box-sizing:border-box">p</span>
      </div>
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
        return { placement: el.getAttribute('data-kxed-placement'), align: el.getAttribute('data-kxed-align'), left: Math.round(box.left), top: Math.round(box.top) }
      })
    },
    { viewport: { width: 800, height: 600 } },
  )
  return result
}

test('side panels flip between start and end, clamp vertically, and RTL maps start and end to physical sides', async () => {
  // LTR 右侧空间不足时从 end 翻到 start，靠近底部时向上贴边。
  const sub = await placeTip({ trigger: { left: 660, top: 540, width: 120, height: 32 }, panel: { width: 200, height: 180 }, placement: 'end' })
  assert.equal(sub.placement, 'start')
  assert.equal(sub.left, 660 - 5 - 200)
  assert.equal(sub.top, 600 - 180 - 8)

  // LTR 左侧空间不足时从 start 翻到 end，并垂直居中。
  const tip = await placeTip({ trigger: { left: 10, top: 200, width: 80, height: 32 }, panel: { width: 160, height: 40 }, placement: 'start' })
  assert.equal(tip.placement, 'end')
  assert.equal(tip.left, 90 + 5)
  assert.equal(tip.top, 196)

  // RTL 下 end 在物理左侧；靠近左缘时翻到物理右侧（placement=start）。
  const rtlSide = await placeTip({ trigger: { left: 20, top: 120, width: 100, height: 32 }, panel: { width: 180, height: 80 }, placement: 'end', dir: 'rtl' })
  assert.equal(rtlSide.placement, 'start')
  assert.equal(rtlSide.left, 120 + 5)

  // RTL 下拉的 start 对齐是右对齐，靠左缘放不下时换成 end 对齐（左对齐）。
  const rtlDrop = await placeTip({ trigger: { left: 12, top: 40, width: 80, height: 32 }, panel: { width: 220, height: 120 }, placement: 'bottom', dir: 'rtl' })
  assert.equal(rtlDrop.placement, 'bottom')
  assert.equal(rtlDrop.align, 'end')
  assert.equal(rtlDrop.left, 12)
})

test('topnav more panel at the end of the header opens fixed below its trigger and stays within viewport bounds', async () => {
  const body = `
    <header style="display:flex;justify-content:flex-end;padding:8px 12px">
      <nav class="kxed-topnav" style="flex:none">
        <ul class="kxed-topnav-list">
          <li class="kxed-topnav-entry kxed-topnav-more" x-data="kxedDisclosure()" x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
            <button id="more-btn" type="button" class="kxed-topnav-trigger" x-ref="trigger" x-on:click="toggle()">更多</button>
            <ul id="more-panel" class="kxed-topnav-panel" data-placement="bottom-end" x-ref="panel" x-show="open" x-cloak>
              <li><a class="kxed-topnav-link" href="#a">导航条目一</a></li>
              <li><a class="kxed-topnav-link" href="#b">导航条目二</a></li>
            </ul>
          </li>
        </ul>
      </nav>
    </header>`

  await within(
    body,
    async (page) => {
      await page.click('#more-btn')
      await reaches(page, '#more-panel', true)
      await page.waitForFunction(() => document.getElementById('more-panel').getAttribute('data-kxed-floating') === 'true')
      await nextFrame(page)

      const metrics = await page.evaluate(() => {
        const trigger = document.getElementById('more-btn').getBoundingClientRect()
        const panel = document.getElementById('more-panel')
        const style = getComputedStyle(panel)
        return {
          position: style.position,
          trigger,
          panel: panel.getBoundingClientRect(),
          vw: window.innerWidth,
        }
      })

      assert.equal(metrics.position, 'fixed')
      assert.ok(metrics.panel.right <= metrics.vw - 4, `panel right ${metrics.panel.right} exceeded viewport ${metrics.vw}`)
      assert.ok(metrics.panel.top >= metrics.trigger.bottom - 2)
    },
    { viewport: { width: 800, height: 500 } },
  )
})

test('table column toggle details panel floats with end alignment, flips upward near bottom, and cleans up', async () => {
  const rows = Array.from({ length: 6 }, (_, i) => `<div class="kxed-table-column-setting"><label><input type="checkbox" checked> Column ${i + 1}</label></div>`).join('')
  const body = `
    <div style="height:500px"></div>
    <div style="display:flex;justify-content:flex-end;padding:8px 16px">
      <details id="col-details" class="kxed-table-column-toggle">
        <summary id="col-summary">列设置</summary>
        <div id="col-panel" data-placement="bottom-end">${rows}</div>
      </details>
    </div>`

  await within(
    body,
    async (page) => {
      for (const width of [800, 480]) {
        await page.setViewportSize({ width, height: 560 })
        await page.click('#col-summary')
        await page.waitForFunction(() => document.getElementById('col-panel').getAttribute('data-kxed-placement') === 'top')
        await nextFrame(page)

        const metrics = await page.evaluate(() => ({
          summary: document.getElementById('col-summary').getBoundingClientRect(),
          panel: document.getElementById('col-panel').getBoundingClientRect(),
          position: getComputedStyle(document.getElementById('col-panel')).position,
          vw: window.innerWidth,
        }))

        assert.equal(metrics.position, 'fixed')
        assert.ok(metrics.panel.bottom <= metrics.summary.top + 2)
        assert.ok(metrics.panel.top >= 0)
        assert.ok(metrics.panel.right <= metrics.vw)

        await page.click('#col-summary')
        await page.waitForFunction(() => !document.getElementById('col-panel').hasAttribute('data-kxed-floating'))
      }
    },
    { viewport: { width: 800, height: 560 } },
  )
})

test('table filter panel floats without stretching summary or pushing content, and closes on outside click or Escape', async () => {
  const body = `
    <div style="display:flex;justify-content:flex-start;padding:12px 16px">
      <details id="filter-details" class="kxed-table-filter-panel">
        <summary id="filter-summary">筛选</summary>
        <div id="filter-panel">
          <div class="kxed-field"><label class="kxed-label">对象</label><input class="kxed-input" type="text"></div>
        </div>
      </details>
    </div>
    <div id="below-table" style="height:360px">table body</div>
    <button id="outside-btn" type="button">outside</button>`

  await within(
    body,
    async (page) => {
      for (const width of [900, 520]) {
        await page.setViewportSize({ width, height: 600 })
        const before = await page.evaluate(() => ({
          summaryWidth: document.getElementById('filter-summary').getBoundingClientRect().width,
          tableTop: document.getElementById('below-table').getBoundingClientRect().top,
        }))
        await page.click('#filter-summary')
        await page.waitForFunction(() => document.getElementById('filter-panel').hasAttribute('data-kxed-floating'))
        await nextFrame(page)

        const opened = await page.evaluate(() => ({
          summaryWidth: document.getElementById('filter-summary').getBoundingClientRect().width,
          tableTop: document.getElementById('below-table').getBoundingClientRect().top,
          position: getComputedStyle(document.getElementById('filter-panel')).position,
        }))
        assert.equal(opened.position, 'fixed')
        assert.ok(Math.abs(opened.summaryWidth - before.summaryWidth) <= 2, 'summary must stay compact when opened')
        assert.ok(Math.abs(opened.tableTop - before.tableTop) <= 2, 'table must not be pushed down')

        if (width === 900) await page.click('#outside-btn')
        else await page.keyboard.press('Escape')
        await page.waitForFunction(() => !document.getElementById('filter-details').open)
      }
    },
    { viewport: { width: 900, height: 600 } },
  )
})

test('kxedSubmenu flips to inline-start near right edge and clamps vertically near bottom', async () => {
  const subItems = Array.from({ length: 8 }, (_, i) => `<div class="kxed-menu-row" role="none"><button type="button" class="kxed-menu-item" role="menuitem">子项 ${i + 1}</button></div>`).join('')
  const body = `
    <div style="height:360px"></div>
    <div style="display:flex;justify-content:flex-end;padding:8px 16px">
      <div class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger:'t', panel:'p'})">
        <button id="menu-trigger" type="button" class="kxed-menu-trigger" x-ref="t" x-on:click="toggle()">菜单</button>
        <div id="menu-panel" class="kxed-menu-panel" data-placement="bottom-end" role="menu" tabindex="-1" x-ref="p" x-show="open" x-cloak>
          <div class="kxed-menu-row kxed-menu-sub" role="none" x-data="kxedSubmenu()" x-on:mouseenter="sub = true" x-on:mouseleave="sub = false">
            <button id="sub-trigger" type="button" class="kxed-menu-item kxed-menu-subtrigger" role="menuitem" aria-haspopup="menu" x-on:click="expand($event)">更多操作</button>
            <div id="sub-panel" class="kxed-menu-panel kxed-menu-submenu" role="menu" tabindex="-1" x-show="sub" x-cloak>${subItems}</div>
          </div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.click('#menu-trigger')
      await reaches(page, '#menu-panel', true)
      await page.click('#sub-trigger')
      await reaches(page, '#sub-panel', true)
      await page.waitForFunction(() => document.getElementById('sub-panel').getAttribute('data-kxed-placement') === 'start')
      await nextFrame(page)

      const metrics = await page.evaluate(() => ({
        trigger: document.getElementById('sub-trigger').getBoundingClientRect(),
        sub: document.getElementById('sub-panel').getBoundingClientRect(),
        vw: window.innerWidth,
        vh: window.innerHeight,
      }))

      assert.ok(metrics.sub.right <= metrics.trigger.left + 2, `expected submenu right ${metrics.sub.right} <= trigger left ${metrics.trigger.left}`)
      assert.ok(metrics.sub.left >= 0 && metrics.sub.right <= metrics.vw)
      assert.ok(metrics.sub.top >= 0 && metrics.sub.bottom <= metrics.vh)
    },
    { viewport: { width: 640, height: 480 } },
  )
})

test('kxedHover tooltip and disclosure popover flip start/end placements within viewport', async () => {
  const body = `
    <div style="display:flex;justify-content:space-between;padding:80px 12px">
      <div class="kxed-overlay-anchor kxed-tooltip" x-data="kxedHover({openDelay:0, closeDelay:0})" x-on:mouseenter="enter()" x-on:mouseleave="leave()" x-on:focusin="focusIn()" x-on:focusout="focusOut($event)">
        <button id="tip-btn" type="button">左缘提示</button>
        <span id="tip-panel" class="kxed-tooltip-panel" data-placement="start" role="tooltip" x-show="open" x-cloak>这是一段较长的提示文案用于触发侧向翻转</span>
      </div>
      <div class="kxed-overlay-anchor" x-data="kxedDisclosure({trigger:'pt', panel:'pp'})" x-on:click.outside="close()">
        <button id="pop-btn" type="button" x-ref="pt" x-on:click="toggle()">右缘弹窗</button>
        <div id="pop-panel" class="kxed-overlay-panel" data-placement="end" role="dialog" tabindex="-1" x-ref="pp" x-show="open" x-cloak>
          <div style="width:180px">右侧空间不足时应翻到左侧显示</div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.focus('#tip-btn')
      await reaches(page, '#tip-panel', true)
      await page.waitForFunction(() => document.getElementById('tip-panel').getAttribute('data-kxed-placement') === 'end')
      await nextFrame(page)
      const tip = await page.evaluate(() => ({
        btn: document.getElementById('tip-btn').getBoundingClientRect(),
        panel: document.getElementById('tip-panel').getBoundingClientRect(),
        vw: window.innerWidth,
      }))
      assert.ok(tip.panel.left >= tip.btn.right - 2)
      assert.ok(tip.panel.right <= tip.vw)

      await page.click('#pop-btn')
      await reaches(page, '#pop-panel', true)
      await page.waitForFunction(() => document.getElementById('pop-panel').getAttribute('data-kxed-placement') === 'start')
      await nextFrame(page)
      const pop = await page.evaluate(() => ({
        btn: document.getElementById('pop-btn').getBoundingClientRect(),
        panel: document.getElementById('pop-panel').getBoundingClientRect(),
      }))
      assert.ok(pop.panel.right <= pop.btn.left + 2)
      assert.ok(pop.panel.left >= 0)
    },
    { viewport: { width: 640, height: 420 } },
  )
})

test('desktop AppSwitcher reuses attachFloating and flips upward when near bottom', async () => {
  const items = Array.from({ length: 8 }, (_, i) => `<a class="kxed-fly-app-item" data-kxed-app-item data-kxed-app-search="app ${i}" href="#app-${i}">App ${i + 1}</a>`).join('')
  const body = `
    <div class="kxed-fly" style="padding:420px 16px 16px">
      <div class="kxed-fly-app-switcher" style="width:240px" x-data="kxedAppSwitcher()" x-bind:data-kxed-switcher-open="openAttr" x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
        <button id="sw-trigger" type="button" class="kxed-fly-app-switcher-trigger" x-ref="trigger" x-on:click="toggle()"><span class="kxed-fly-app-switcher-label">Workspace</span></button>
        <div id="sw-panel" class="kxed-fly-app-switcher-panel" role="menu" tabindex="-1" x-ref="panel" x-show="open" x-cloak>
          <div class="kxed-fly-app-switcher-body">${items}</div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.click('#sw-trigger')
      await reaches(page, '#sw-panel', true)
      await page.waitForFunction(() => document.getElementById('sw-panel').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)
      const metrics = await page.evaluate(() => ({
        trigger: document.getElementById('sw-trigger').getBoundingClientRect(),
        panel: document.getElementById('sw-panel').getBoundingClientRect(),
        floating: document.getElementById('sw-panel').getAttribute('data-kxed-floating'),
      }))
      assert.equal(metrics.floating, 'true')
      assert.ok(metrics.panel.bottom <= metrics.trigger.top + 2)
      assert.ok(metrics.panel.top >= 0)
    },
    { viewport: { width: 1024, height: 500 } },
  )
})

test('RTL floating dropdown clamps horizontally inside viewport without clipping', async () => {
  const body = `
    <div dir="rtl" style="display:flex;justify-content:flex-end;padding:24px 8px">
      <div class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger:'t', panel:'p'})">
        <button id="rtl-trigger" type="button" class="kxed-menu-trigger" x-ref="t" x-on:click="toggle()">القائمة</button>
        <div id="rtl-panel" class="kxed-menu-panel" data-placement="bottom-start" role="menu" tabindex="-1" x-ref="p" x-show="open" x-cloak>
          <div class="kxed-menu-row" role="none"><button type="button" class="kxed-menu-item" role="menuitem">عنصر قائمة طويل للتحقق من عدم القص</button></div>
        </div>
      </div>
    </div>`

  await within(
    body,
    async (page) => {
      await page.click('#rtl-trigger')
      await reaches(page, '#rtl-panel', true)
      await page.waitForFunction(() => document.getElementById('rtl-panel').getAttribute('data-kxed-floating') === 'true')
      await nextFrame(page)
      const metrics = await page.evaluate(() => ({
        panel: document.getElementById('rtl-panel').getBoundingClientRect(),
        vw: window.innerWidth,
      }))
      assert.ok(metrics.panel.left >= 0, `RTL panel clipped on left: ${metrics.panel.left}`)
      assert.ok(metrics.panel.right <= metrics.vw, `RTL panel clipped on right: ${metrics.panel.right} > ${metrics.vw}`)
    },
    { viewport: { width: 640, height: 400 } },
  )
})

test('sticky fixed-end row menu paints above subsequent sticky action cells in modern Chromium', async () => {
  const row = (i) => `
    <tr class="kxed-table-row">
      <td class="kxed-table-cell" style="min-width:640px">Row ${i}</td>
      <td class="kxed-table-cell kxed-table-fixed-end" data-pin="end" style="min-width:140px">
        <div class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger:'t', panel:'p'})">
          <button id="more-${i}" type="button" class="kxed-menu-trigger" aria-haspopup="menu" x-bind:aria-expanded="open" x-ref="t" x-on:click="toggle()">更多</button>
          <div id="menu-${i}" class="kxed-menu-panel" data-placement="bottom-end" role="menu" tabindex="-1" x-ref="p" x-show="open" x-cloak>
            <div class="kxed-menu-row" role="none"><button type="button" class="kxed-menu-item" role="menuitem">编辑 ${i}</button></div>
            <div class="kxed-menu-row" role="none"><button type="button" class="kxed-menu-item" role="menuitem">查看详情 ${i}</button></div>
            <div class="kxed-menu-row" role="none"><button type="button" class="kxed-menu-item" role="menuitem">删除 ${i}</button></div>
          </div>
        </div>
      </td>
    </tr>`
  const body = `
    <div class="kxed-table-scroll" style="max-width:480px;overflow-x:auto">
      <table class="kxed-table">
        <tbody class="kxed-table-body">${[1, 2, 3, 4].map(row).join('')}</tbody>
      </table>
    </div>`

  await within(
    body,
    async (page) => {
      await page.click('#more-1')
      await reaches(page, '#menu-1', true)
      await page.waitForFunction(() => document.getElementById('menu-1').getAttribute('data-kxed-floating') === 'true')
      await nextFrame(page)
      const hit = await page.evaluate(() => {
        const panel = document.getElementById('menu-1')
        const rect = panel.getBoundingClientRect()
        const centerX = rect.left + rect.width / 2
        const hits = [rect.top + 12, rect.top + rect.height / 2, rect.bottom - 12].map((y) => document.elementFromPoint(centerX, y))
        const cell1Z = Number(getComputedStyle(document.getElementById('more-1').closest('td')).zIndex)
        const cell2Z = Number(getComputedStyle(document.getElementById('more-2').closest('td')).zIndex)
        return { inPanel: hits.every((el) => panel.contains(el)), topTag: hits.map((el) => el?.tagName), cell1Z, cell2Z }
      })
      assert.ok(hit.cell1Z > hit.cell2Z, `open sticky cell z-index (${hit.cell1Z}) must exceed next row (${hit.cell2Z})`)
      assert.ok(hit.inPanel, `menu covered by ${hit.topTag} instead of #menu-1`)
    },
    { viewport: { width: 800, height: 600 } },
  )
})
