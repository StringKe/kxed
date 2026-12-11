import assert from 'node:assert/strict'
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
      <div id="token-anchor" class="kxed-overlay-anchor kxed-tooltip" style="--kxed-delay-hover-open: 0s; --kxed-delay-hover-close: 50ms" data-kxed-tooltip="">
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
