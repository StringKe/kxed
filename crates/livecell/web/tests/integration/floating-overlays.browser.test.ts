import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, nextFrame, openPage, type OpenPageOptions } from '#tests/real-browser'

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
  ${asset('panel.css')}
  ${asset('panel-topnav.css')}
  ${asset('table-tools.css')}
  ${asset('table-view.css')}
  ${asset('menu.css')}
  ${asset('overlay.css')}
  ${asset('app-switcher.css')}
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

// 一个说明面板：按参数摆放触发键、面板尺寸、期望方向与书写方向，聚焦后量面板实际落点。
async function placeTip({ trigger, panel, placement, dir = 'ltr' }: { trigger: { left: number; top: number; width: number; height: number }; panel: { width: number; height: number }; placement: string; dir?: string }) {
  const body = `
    <div dir="${dir}">
      <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" style="position:fixed;left:${trigger.left}px;top:${trigger.top}px">
        <button id="trigger" type="button" style="width:${trigger.width}px;height:${trigger.height}px;padding:0;border:0">t</button>
        <span id="panel" class="kxed-tooltip-panel" data-placement="${placement}" role="tooltip" hidden="" style="width:${panel.width}px;height:${panel.height}px;padding:0;border:0;box-sizing:border-box">p</span>
      </div>
    </div>`
  let result: { placement: string | null; align: string | null; left: number; top: number } | undefined
  await within(
    body,
    async (page) => {
      await page.focus('#trigger')
      await page.waitForFunction(() => window.element('#panel').hasAttribute('data-kxed-placement'))
      result = await page.evaluate(() => {
        const el = window.element('#panel')
        const box = el.getBoundingClientRect()
        return { placement: el.getAttribute('data-kxed-placement'), align: el.getAttribute('data-kxed-align'), left: Math.round(box.left), top: Math.round(box.top) }
      })
    },
    { viewport: { width: 800, height: 600 } },
  )
  return defined(result, '面板落点')
}

it('侧向面板在 start 与 end 之间翻转、纵向贴边，RTL 下 start、end 对应相反的物理侧', async () => {
  // LTR 右侧空间不足时从 end 翻到 start，靠近底部时向上贴边。
  const sub = await placeTip({ trigger: { left: 660, top: 540, width: 120, height: 32 }, panel: { width: 200, height: 180 }, placement: 'end' })
  expect(sub.placement).toBe('start')
  expect(sub.left).toBe(660 - 5 - 200)
  expect(sub.top).toBe(600 - 180 - 8)

  // LTR 左侧空间不足时从 start 翻到 end，并垂直居中。
  const tip = await placeTip({ trigger: { left: 10, top: 200, width: 80, height: 32 }, panel: { width: 160, height: 40 }, placement: 'start' })
  expect(tip.placement).toBe('end')
  expect(tip.left).toBe(90 + 5)
  expect(tip.top).toBe(196)

  // RTL 下 end 在物理左侧；靠近左缘时翻到物理右侧（placement=start）。
  const rtlSide = await placeTip({ trigger: { left: 20, top: 120, width: 100, height: 32 }, panel: { width: 180, height: 80 }, placement: 'end', dir: 'rtl' })
  expect(rtlSide.placement).toBe('start')
  expect(rtlSide.left).toBe(120 + 5)

  // RTL 下拉的 start 对齐是右对齐，靠左缘放不下时换成 end 对齐（左对齐）。
  const rtlDrop = await placeTip({ trigger: { left: 12, top: 40, width: 80, height: 32 }, panel: { width: 220, height: 120 }, placement: 'bottom', dir: 'rtl' })
  expect(rtlDrop.placement).toBe('bottom')
  expect(rtlDrop.align).toBe('end')
  expect(rtlDrop.left).toBe(12)
})

it('页头末端的顶部导航「更多」面板以 fixed 定位开在触发键下方，不超出视口', async () => {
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
      await expectReached(page, '#more-panel', true)
      await page.waitForFunction(() => window.element('#more-panel').getAttribute('data-kxed-floating') === 'true')
      await nextFrame(page)

      const metrics = await page.evaluate(() => {
        const trigger = window.element('#more-btn').getBoundingClientRect()
        const panel = window.element('#more-panel')
        const style = getComputedStyle(panel)
        return {
          position: style.position,
          trigger,
          panel: panel.getBoundingClientRect(),
          vw: window.innerWidth,
        }
      })

      expect(metrics.position).toBe('fixed')
      expect(metrics.panel.right <= metrics.vw - 4, `面板右缘 ${metrics.panel.right} 超出视口 ${metrics.vw}`).toBeTruthy()
      expect(metrics.panel.top >= metrics.trigger.bottom - 2).toBeTruthy()
    },
    { viewport: { width: 800, height: 500 } },
  )
})

it('表格列设置面板靠近底部时向上浮出且不超出视口，关闭后清理浮层定位', async () => {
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
        await page.waitForFunction(() => window.element('#col-panel').getAttribute('data-kxed-placement') === 'top')
        await nextFrame(page)

        const metrics = await page.evaluate(() => ({
          summary: window.element('#col-summary').getBoundingClientRect(),
          panel: window.element('#col-panel').getBoundingClientRect(),
          position: getComputedStyle(window.element('#col-panel')).position,
          vw: window.innerWidth,
        }))

        expect(metrics.position).toBe('fixed')
        expect(metrics.panel.bottom <= metrics.summary.top + 2).toBeTruthy()
        expect(metrics.panel.top >= 0).toBeTruthy()
        expect(metrics.panel.right <= metrics.vw).toBeTruthy()

        await page.click('#col-summary')
        await page.waitForFunction(() => !window.element('#col-panel').hasAttribute('data-kxed-floating'))
      }
    },
    { viewport: { width: 800, height: 560 } },
  )
})

it('表格筛选面板浮出时不拉宽标题也不下推内容，点击外部或按 Escape 时关闭', async () => {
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
          summaryWidth: window.element('#filter-summary').getBoundingClientRect().width,
          tableTop: window.element('#below-table').getBoundingClientRect().top,
        }))
        await page.click('#filter-summary')
        await page.waitForFunction(() => window.element('#filter-panel').hasAttribute('data-kxed-floating'))
        await nextFrame(page)

        const opened = await page.evaluate(() => ({
          summaryWidth: window.element('#filter-summary').getBoundingClientRect().width,
          tableTop: window.element('#below-table').getBoundingClientRect().top,
          position: getComputedStyle(window.element('#filter-panel')).position,
        }))
        expect(opened.position).toBe('fixed')
        expect(Math.abs(opened.summaryWidth - before.summaryWidth) <= 2, '打开后 summary 必须保持原宽').toBeTruthy()
        expect(Math.abs(opened.tableTop - before.tableTop) <= 2, '表格不得被下推').toBeTruthy()

        if (width === 900) await page.click('#outside-btn')
        else await page.keyboard.press('Escape')
        await page.waitForFunction(() => !window.element<HTMLDetailsElement>('#filter-details').open)
      }
    },
    { viewport: { width: 900, height: 600 } },
  )
})

it('kxedSubmenu 靠近右缘时翻到 inline-start 侧，靠近底部时纵向贴边', async () => {
  const subItems = Array.from({ length: 8 }, (_, i) => `<div class="kxed-menu-row" role="none"><button type="button" class="kxed-menu-item" role="menuitem">子项 ${i + 1}</button></div>`).join('')
  const body = `
    <div style="height:360px"></div>
    <div style="display:flex;justify-content:flex-end;padding:8px 16px">
      <div class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger:'t', panel:'p'})">
        <button id="menu-trigger" type="button" class="kxed-menu-trigger" x-ref="t" x-on:click="toggle()">菜单</button>
        <div id="menu-panel" class="kxed-menu-panel" data-placement="bottom-end" role="menu" tabindex="-1" x-ref="p" x-show="open" x-cloak>
          <div class="kxed-menu-row kxed-menu-sub" role="none" x-data="kxedSubmenu()" x-on:mouseenter="enter()" x-on:mouseleave="leave()">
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
      await expectReached(page, '#menu-panel', true)
      await page.click('#sub-trigger')
      await expectReached(page, '#sub-panel', true)
      await page.waitForFunction(() => window.element('#sub-panel').getAttribute('data-kxed-placement') === 'start')
      await nextFrame(page)

      const metrics = await page.evaluate(() => ({
        trigger: window.element('#sub-trigger').getBoundingClientRect(),
        sub: window.element('#sub-panel').getBoundingClientRect(),
        vw: window.innerWidth,
        vh: window.innerHeight,
      }))

      expect(metrics.sub.right <= metrics.trigger.left + 2, `子菜单右缘 ${metrics.sub.right} 应不超过触发键左缘 ${metrics.trigger.left}`).toBeTruthy()
      expect(metrics.sub.left >= 0 && metrics.sub.right <= metrics.vw).toBeTruthy()
      expect(metrics.sub.top >= 0 && metrics.sub.bottom <= metrics.vh).toBeTruthy()
    },
    { viewport: { width: 640, height: 480 } },
  )
})

it('kxedHover 提示与 disclosure 浮层在视口内于 start 与 end 之间翻转', async () => {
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
      await expectReached(page, '#tip-panel', true)
      await page.waitForFunction(() => window.element('#tip-panel').getAttribute('data-kxed-placement') === 'end')
      await nextFrame(page)
      const tip = await page.evaluate(() => ({
        btn: window.element('#tip-btn').getBoundingClientRect(),
        panel: window.element('#tip-panel').getBoundingClientRect(),
        vw: window.innerWidth,
      }))
      expect(tip.panel.left >= tip.btn.right - 2).toBeTruthy()
      expect(tip.panel.right <= tip.vw).toBeTruthy()

      await page.click('#pop-btn')
      await expectReached(page, '#pop-panel', true)
      await page.waitForFunction(() => window.element('#pop-panel').getAttribute('data-kxed-placement') === 'start')
      await nextFrame(page)
      const pop = await page.evaluate(() => ({
        btn: window.element('#pop-btn').getBoundingClientRect(),
        panel: window.element('#pop-panel').getBoundingClientRect(),
      }))
      expect(pop.panel.right <= pop.btn.left + 2).toBeTruthy()
      expect(pop.panel.left >= 0).toBeTruthy()
    },
    { viewport: { width: 640, height: 420 } },
  )
})

it('桌面端 AppSwitcher 靠近底部时经 attachFloating 向上翻开', async () => {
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
      await expectReached(page, '#sw-panel', true)
      await page.waitForFunction(() => window.element('#sw-panel').getAttribute('data-kxed-placement') === 'top')
      await nextFrame(page)
      const metrics = await page.evaluate(() => ({
        trigger: window.element('#sw-trigger').getBoundingClientRect(),
        panel: window.element('#sw-panel').getBoundingClientRect(),
        floating: window.element('#sw-panel').getAttribute('data-kxed-floating'),
      }))
      expect(metrics.floating).toBe('true')
      expect(metrics.panel.bottom <= metrics.trigger.top + 2).toBeTruthy()
      expect(metrics.panel.top >= 0).toBeTruthy()
    },
    { viewport: { width: 1024, height: 500 } },
  )
})

it('RTL 下浮出的下拉水平收在视口内，不被裁切', async () => {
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
      await expectReached(page, '#rtl-panel', true)
      await page.waitForFunction(() => window.element('#rtl-panel').getAttribute('data-kxed-floating') === 'true')
      await nextFrame(page)
      const metrics = await page.evaluate(() => ({
        panel: window.element('#rtl-panel').getBoundingClientRect(),
        vw: window.innerWidth,
      }))
      expect(metrics.panel.left >= 0, `RTL 面板左侧被裁切：${metrics.panel.left}`).toBeTruthy()
      expect(metrics.panel.right <= metrics.vw, `RTL 面板右侧被裁切：${metrics.panel.right} > ${metrics.vw}`).toBeTruthy()
    },
    { viewport: { width: 640, height: 400 } },
  )
})

it('sticky 末列里的行菜单盖在后续行的 sticky 操作格之上', async () => {
  const row = (i: number) => `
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
      await expectReached(page, '#menu-1', true)
      await page.waitForFunction(() => window.element('#menu-1').getAttribute('data-kxed-floating') === 'true')
      await nextFrame(page)
      const hit = await page.evaluate(() => {
        const panel = window.element('#menu-1')
        const rect = panel.getBoundingClientRect()
        // 面板与触发键右缘对齐，只有靠右这一侧压在下面几行的固定格上。
        const x = rect.right - 12
        const hits = [rect.top + 12, rect.top + rect.height / 2, rect.bottom - 12].map((y) => document.elementFromPoint(x, y))
        const cell = window.defined(window.element('#more-2').closest('td')).getBoundingClientRect()
        return { overCell: x > cell.left && x < cell.right && rect.bottom > cell.bottom, inPanel: hits.every((el) => panel.contains(el)), topTag: hits.map((el) => el?.tagName) }
      })
      expect(hit.overCell, '菜单应伸到下一行的操作格上方').toBeTruthy()
      expect(hit.inPanel, `菜单被 ${hit.topTag.join()} 盖住，最上层应是 #menu-1`).toBeTruthy()
    },
    { viewport: { width: 800, height: 600 } },
  )
})
