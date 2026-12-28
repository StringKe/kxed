import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 30_000)

afterAll(async () => {
  await browser?.close()
})

test('delegated tooltipPlugin opens on hover delay, closes on leave delay, supports focus and Escape', async () => {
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
    assert.equal(await page.isVisible('#kxed-tooltip-t1'), false)
    await page.hover('#tip-trigger')
    await page.waitForSelector('#kxed-tooltip-t1', { state: 'visible', timeout: 1_000 })
    assert.equal(await page.getAttribute('#tip-anchor', 'data-open'), 'true')

    await page.hover('#away')
    await page.waitForSelector('#kxed-tooltip-t1', { state: 'hidden', timeout: 1_000 })
    assert.equal(await page.getAttribute('#tip-anchor', 'data-open'), null)

    // Focus opens immediately without waiting for openDelay
    await page.focus('#tip-trigger')
    assert.equal(await page.isVisible('#kxed-tooltip-t1'), true)

    // Escape closes tooltip and stops propagation when panel is shown
    await page.keyboard.press('Escape')
    await nextFrame(page)
    assert.equal(await page.isVisible('#kxed-tooltip-t1'), false)

    // CSS token delays work when data attributes are omitted
    await page.hover('#token-trigger')
    await page.waitForSelector('#kxed-tooltip-t2', { state: 'visible', timeout: 1_000 })
    await page.hover('#away')
    await page.waitForSelector('#kxed-tooltip-t2', { state: 'hidden', timeout: 1_000 })
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

test('arrow tooltip centers on its trigger, shifts inside the viewport with the arrow still on the trigger, and flips below', async () => {
  const tip = (id, style) => `
    <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" style="position: absolute; ${style}">
      <button id="${id}" type="button" style="width: 16px; height: 16px; padding: 0">?</button>
      <span id="${id}-panel" class="kxed-tooltip-panel" data-placement="top" role="tooltip" hidden="" style="width: 200px">Explains the field<span class="kxed-tooltip-arrow" aria-hidden="true"></span></span>
    </div>`
  const css = (name) => readFileSync(new URL(`../../../assets/${name}.css`, import.meta.url), 'utf8')
  const head = `<style>${css('tokens')}${css('tokens-components')}${css('overlay')}</style>`
  const body = `
    <div id="host" style="--kxed-delay-tooltip-open: 0ms; --kxed-delay-tooltip-close: 0ms">
      ${tip('left', 'left: 12px; top: 300px')}
      ${tip('middle', 'left: 392px; top: 300px')}
      ${tip('right', 'right: 12px; top: 300px')}
      ${tip('flip', 'left: 392px; top: 4px')}
    </div>`
  const { page, failures, close } = await openPage(browser, body, { head, viewport: { width: 800, height: 600 } })
  const measure = (id) =>
    page.evaluate((id) => {
      const trigger = document.getElementById(id).getBoundingClientRect()
      const panel = document.getElementById(`${id}-panel`)
      const box = panel.getBoundingClientRect()
      const arrow = panel.querySelector('.kxed-tooltip-arrow').getBoundingClientRect()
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
      await page.waitForFunction((id) => document.getElementById(`${id}-panel`).hasAttribute('data-kxed-placement'), id, { timeout: 1_000 })
      const m = await measure(id)
      assert.ok(m.left >= 8 && m.right <= 792, `${id} panel stays inside the viewport: ${JSON.stringify(m)}`)
      assert.ok(Math.abs(m.arrowCenter - m.triggerCenter) <= 1, `${id} arrow points at the trigger: ${JSON.stringify(m)}`)
      if (id === 'flip') {
        assert.equal(m.placement, 'bottom')
        assert.equal(Math.round(m.top - m.triggerBottom), 7)
        assert.ok(m.arrowTop < m.top, `flipped arrow sits on the top edge: ${JSON.stringify(m)}`)
      } else {
        assert.equal(m.placement, 'top')
        assert.equal(Math.round(m.triggerTop - m.bottom), 7)
        assert.ok(m.arrowBottom > m.bottom, `arrow sits on the bottom edge: ${JSON.stringify(m)}`)
      }
      if (id === 'middle') assert.ok(Math.abs((m.left + m.right) / 2 - m.triggerCenter) <= 1, `middle panel is centered: ${JSON.stringify(m)}`)
      await page.keyboard.press('Escape')
      await nextFrame(page)
    }
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

test('opening a tooltip at the edge of a scroll container never lays it out as overflow', async () => {
  const css = (name) => readFileSync(new URL(`../../../assets/${name}.css`, import.meta.url), 'utf8')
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
      window.__overflow = []
      const scroll = document.getElementById('scroll')
      const original = Element.prototype.getClientRects
      Element.prototype.getClientRects = function () {
        if (scroll.scrollWidth > scroll.clientWidth) window.__overflow.push(scroll.scrollWidth)
        return original.call(this)
      }
    })
    await page.hover('#edge')
    await page.waitForSelector('#edge-panel[data-kxed-placement]', { timeout: 1_000 })
    assert.deepEqual(await page.evaluate(() => window.__overflow), [])
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})

test('inline data-kxed-tooltip-text reuses a single global tooltip panel with aria-describedby, hover switching, focus and Escape', async () => {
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
    assert.equal(await page.locator('.kxed-tooltip-panel').count(), 0)

    // Hovering cell A lazily creates the singleton panel and appends aria-describedby
    await page.hover('#cell-a')
    await page.waitForSelector('#kxed-tooltip-singleton', { state: 'visible', timeout: 1_000 })
    assert.equal(await page.locator('.kxed-tooltip-panel').count(), 1)
    assert.equal(await page.textContent('#kxed-tooltip-singleton'), 'authz_change')
    assert.equal(await page.getAttribute('#kxed-tooltip-singleton', 'data-placement'), 'top')
    assert.equal(await page.getAttribute('#cell-a', 'aria-describedby'), 'existing-note kxed-tooltip-singleton')

    // Moving directly to cell B reuses the exact same singleton panel, restores cell A aria-describedby, and updates placement
    await page.hover('#cell-b')
    await page.waitForFunction(() => document.getElementById('kxed-tooltip-singleton')?.textContent === 'entity_updated')
    assert.equal(await page.locator('.kxed-tooltip-panel').count(), 1)
    assert.equal(await page.getAttribute('#kxed-tooltip-singleton', 'data-placement'), 'bottom')
    assert.equal(await page.getAttribute('#cell-a', 'aria-describedby'), 'existing-note')
    assert.equal(await page.getAttribute('#cell-b', 'aria-describedby'), 'kxed-tooltip-singleton')

    // Leaving hides the singleton and removes aria-describedby when none existed before
    await page.hover('#away')
    await page.waitForSelector('#kxed-tooltip-singleton', { state: 'hidden', timeout: 1_000 })
    assert.equal(await page.getAttribute('#cell-b', 'aria-describedby'), null)

    // Keyboard focus opens immediately and Escape closes
    await page.focus('#cell-a')
    assert.equal(await page.isVisible('#kxed-tooltip-singleton'), true)
    assert.equal(await page.textContent('#kxed-tooltip-singleton'), 'authz_change')
    await page.keyboard.press('Escape')
    await nextFrame(page)
    assert.equal(await page.isVisible('#kxed-tooltip-singleton'), false)
    assert.equal(await page.getAttribute('#cell-a', 'aria-describedby'), 'existing-note')
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})
