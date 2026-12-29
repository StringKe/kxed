import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

type OverflowWindow = typeof window & { __overflow: number[] }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 30_000)

afterAll(async () => {
  await browser?.close()
})

it('委托的 tooltipPlugin 按悬停延迟打开、离开延迟关闭，支持聚焦与 Escape', async () => {
  const body = `
    <div id="host">
      <div id="tip-anchor" class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" data-kxed-open-delay="60" data-kxed-close-delay="60">
        <button id="tip-trigger" type="button" aria-describedby="kxed-tooltip-t1">Info</button>
        <span id="kxed-tooltip-t1" class="kxed-tooltip-panel" data-placement="top" role="tooltip" hidden="">Helpful tip</span>
      </div>
      <div id="token-anchor" class="kxed-overlay-anchor kxed-tooltip" style="--kxed-delay-tooltip-open: 0s; --kxed-delay-tooltip-close: 50ms" data-kxed-tooltip="">
        <button id="token-trigger" type="button" aria-describedby="kxed-tooltip-t2">Token</button>
        <span id="kxed-tooltip-t2" class="kxed-tooltip-panel" data-placement="top" role="tooltip" hidden="">Token tip</span>
      </div>
      <p id="away">away</p>
    </div>`
  const { page, failures, close } = await openPage(browser, body, { viewport: { width: 800, height: 600 } })
  try {
    expect(await page.isVisible('#kxed-tooltip-t1')).toBe(false)
    await page.hover('#tip-trigger')
    await page.waitForSelector('#kxed-tooltip-t1', { state: 'visible', timeout: 1_000 })
    expect(await page.getAttribute('#tip-anchor', 'data-open')).toBe('true')

    await page.hover('#away')
    await page.waitForSelector('#kxed-tooltip-t1', { state: 'hidden', timeout: 1_000 })
    expect(await page.getAttribute('#tip-anchor', 'data-open')).toBe(null)

    // Focus opens immediately without waiting for openDelay
    await page.focus('#tip-trigger')
    expect(await page.isVisible('#kxed-tooltip-t1')).toBe(true)

    // Escape closes tooltip and stops propagation when panel is shown
    await page.keyboard.press('Escape')
    await nextFrame(page)
    expect(await page.isVisible('#kxed-tooltip-t1')).toBe(false)

    // CSS token delays work when data attributes are omitted
    await page.hover('#token-trigger')
    await page.waitForSelector('#kxed-tooltip-t2', { state: 'visible', timeout: 1_000 })
    await page.hover('#away')
    await page.waitForSelector('#kxed-tooltip-t2', { state: 'hidden', timeout: 1_000 })
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('带箭头的提示在触发键上居中，靠边时移进视口且箭头仍指向触发键，上方放不下时翻到下方', async () => {
  const tip = (id: string, style: string) => `
    <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" style="position: absolute; ${style}">
      <button id="${id}" type="button" style="width: 16px; height: 16px; padding: 0">?</button>
      <span id="${id}-panel" class="kxed-tooltip-panel" data-placement="top" role="tooltip" hidden="" style="width: 200px">Explains the field<span class="kxed-tooltip-arrow" aria-hidden="true"></span></span>
    </div>`
  const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
  const head = `<style>${css('tokens')}${css('tokens-components')}${css('livecell')}${css('overlay')}</style>`
  const body = `
    <div id="host" style="--kxed-delay-tooltip-open: 0ms; --kxed-delay-tooltip-close: 0ms">
      ${tip('left', 'left: 12px; top: 300px')}
      ${tip('middle', 'left: 392px; top: 300px')}
      ${tip('right', 'right: 12px; top: 300px')}
      ${tip('flip', 'left: 392px; top: 4px')}
    </div>`
  const { page, failures, close } = await openPage(browser, body, { head, viewport: { width: 800, height: 600 } })
  const measure = (id: string) =>
    page.evaluate((id) => {
      const trigger = window.element(`#${id}`).getBoundingClientRect()
      const panel = window.element(`#${id}-panel`)
      const box = panel.getBoundingClientRect()
      const arrow = window.element('.kxed-tooltip-arrow', panel).getBoundingClientRect()
      return {
        placement: panel.getAttribute('data-kxed-placement'),
        left: box.left,
        right: box.right,
        top: box.top,
        bottom: box.bottom,
        triggerTop: trigger.top,
        triggerBottom: trigger.bottom,
        triggerCenter: trigger.left + trigger.width / 2,
        arrowCenter: arrow.left + arrow.width / 2,
        arrowTop: arrow.top,
        arrowBottom: arrow.bottom,
      }
    }, id)
  try {
    for (const id of ['left', 'middle', 'right', 'flip']) {
      await page.focus(`#${id}`)
      await page.waitForFunction((id) => window.element(`#${id}-panel`).hasAttribute('data-kxed-placement'), id, { timeout: 1_000 })
      const m = await measure(id)
      expect(m.left >= 8 && m.right <= 792, `${id} 面板应留在视口内：${JSON.stringify(m)}`).toBeTruthy()
      expect(Math.abs(m.arrowCenter - m.triggerCenter) <= 1, `${id} 箭头应指向触发键：${JSON.stringify(m)}`).toBeTruthy()
      if (id === 'flip') {
        expect(m.placement).toBe('bottom')
        expect(Math.round(m.top - m.triggerBottom)).toBe(7)
        expect(m.arrowTop < m.top, `翻转后的箭头应在上沿：${JSON.stringify(m)}`).toBeTruthy()
      } else {
        expect(m.placement).toBe('top')
        expect(Math.round(m.triggerTop - m.bottom)).toBe(7)
        expect(m.arrowBottom > m.bottom, `箭头应在下沿：${JSON.stringify(m)}`).toBeTruthy()
      }
      if (id === 'middle') expect(Math.abs((m.left + m.right) / 2 - m.triggerCenter) <= 1, `中间的面板应居中：${JSON.stringify(m)}`).toBeTruthy()
      await page.keyboard.press('Escape')
      await nextFrame(page)
    }
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('在滚动容器边缘打开提示时，任何时刻都不按溢出布局', async () => {
  const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
  const head = `<style>body{margin:0}${css('tokens')}${css('tokens-components')}${css('overlay')}</style>`
  const body = `
    <div id="scroll" style="width: 200px; overflow-x: auto; text-align: right; padding-top: 60px">
      <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" data-kxed-open-delay="0">
        <button id="edge" type="button">...</button>
        <span id="edge-panel" class="kxed-tooltip-panel" data-placement="top" role="tooltip" hidden="" style="white-space: nowrap">A long explanation</span>
      </div>
    </div>`
  const { page, failures, close } = await openPage(browser, body, { head })
  try {
    // 只在布局被读取的时刻出现的溢出肉眼看不到，却会让滚动区留下滚动条；逐次读布局时记下。
    await page.evaluate(() => {
      const overflow: number[] = []
      ;(window as OverflowWindow).__overflow = overflow
      const scroll = window.element('#scroll')
      const original: Element['getClientRects'] = Reflect.get(Element.prototype, 'getClientRects')
      Element.prototype.getClientRects = function () {
        if (scroll.scrollWidth > scroll.clientWidth) overflow.push(scroll.scrollWidth)
        return original.call(this)
      }
    })
    await page.hover('#edge')
    await page.waitForSelector('#edge-panel[data-kxed-placement]', { timeout: 1_000 })
    expect(await page.evaluate(() => (window as OverflowWindow).__overflow)).toStrictEqual([])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('data-kxed-tooltip-text 复用一个全局提示面板：维护 aria-describedby，支持悬停切换、聚焦与 Escape', async () => {
  const body = `
    <div id="host" style="--kxed-delay-tooltip-open: 0ms; --kxed-delay-tooltip-close: 40ms">
      <button id="cell-a" type="button" data-kxed-tooltip-text="authz_change" aria-describedby="existing-note">权限变更</button>
      <button id="cell-b" type="button" data-kxed-tooltip-text="entity_updated" data-kxed-tooltip-placement="bottom">更新实体</button>
      <span id="existing-note" hidden>existing</span>
      <p id="away">away</p>
    </div>`
  const { page, failures, close } = await openPage(browser, body, { viewport: { width: 800, height: 600 } })
  try {
    // Before any interaction, zero tooltip panel nodes exist in DOM
    expect(await page.locator('.kxed-tooltip-panel').count()).toBe(0)

    // Hovering cell A lazily creates the singleton panel and appends aria-describedby
    await page.hover('#cell-a')
    await page.waitForSelector('#kxed-tooltip-singleton', { state: 'visible', timeout: 1_000 })
    expect(await page.locator('.kxed-tooltip-panel').count()).toBe(1)
    expect(await page.textContent('#kxed-tooltip-singleton')).toBe('authz_change')
    expect(await page.getAttribute('#kxed-tooltip-singleton', 'data-placement')).toBe('top')
    expect(await page.getAttribute('#cell-a', 'aria-describedby')).toBe('existing-note kxed-tooltip-singleton')

    // Moving directly to cell B reuses the exact same singleton panel, restores cell A aria-describedby, and updates placement
    await page.hover('#cell-b')
    await page.waitForFunction(() => document.querySelector('#kxed-tooltip-singleton')?.textContent === 'entity_updated')
    expect(await page.locator('.kxed-tooltip-panel').count()).toBe(1)
    expect(await page.getAttribute('#kxed-tooltip-singleton', 'data-placement')).toBe('bottom')
    expect(await page.getAttribute('#cell-a', 'aria-describedby')).toBe('existing-note')
    expect(await page.getAttribute('#cell-b', 'aria-describedby')).toBe('kxed-tooltip-singleton')

    // Leaving hides the singleton and removes aria-describedby when none existed before
    await page.hover('#away')
    await page.waitForSelector('#kxed-tooltip-singleton', { state: 'hidden', timeout: 1_000 })
    expect(await page.getAttribute('#cell-b', 'aria-describedby')).toBe(null)

    // Keyboard focus opens immediately and Escape closes
    await page.focus('#cell-a')
    expect(await page.isVisible('#kxed-tooltip-singleton')).toBe(true)
    expect(await page.textContent('#kxed-tooltip-singleton')).toBe('authz_change')
    await page.keyboard.press('Escape')
    await nextFrame(page)
    expect(await page.isVisible('#kxed-tooltip-singleton')).toBe(false)
    expect(await page.getAttribute('#cell-a', 'aria-describedby')).toBe('existing-note')
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})
