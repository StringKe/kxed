import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// 按下反馈读真实指针：悬停、按下鼠标键，再读计算样式。控件下移 --kxed-press-shift（1px）并换底色，条目行只换底色；Alert 离开阶段的收拢曲线是 --kxed-ease-in。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const snapshot = (element) => {
  const style = getComputedStyle(element)
  return { shift: new DOMMatrix(style.transform === 'none' ? undefined : style.transform).f, color: style.backgroundColor, image: style.backgroundImage, transition: style.transitionProperty.split(', ') }
}

const settled = (element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished))

// 鼠标键在控件外松开，不触发点击。
async function press(page, locator) {
  await locator.scrollIntoViewIfNeeded()
  const rest = await locator.evaluate(snapshot)
  await locator.hover()
  await locator.evaluate(settled)
  const hovered = await locator.evaluate(snapshot)
  await page.mouse.down()
  await locator.evaluate(settled)
  const pressed = await locator.evaluate(snapshot)
  await page.mouse.move(0, 0)
  await page.mouse.up()
  return { rest, hovered, pressed }
}

function assertPressed(name, { rest, hovered, pressed }, shifts) {
  assert.equal(pressed.shift - rest.shift, shifts ? 1 : 0, `${name}: pressed shift`)
  if (shifts) assert.ok(rest.transition.includes('transform'), `${name}: resting transition ${rest.transition} has no transform`)
  assert.ok(pressed.color !== hovered.color || pressed.image !== hovered.image, `${name}: pressed look equals hovered look`)
}

async function assertPressedAll(page, selectors, shifts) {
  for (const selector of selectors) {
    const locator = page.locator(selector).filter({ visible: true }).first()
    assert.equal(await locator.count(), 1, `${selector} is on the page`)
    assertPressed(selector, await press(page, locator), shifts)
  }
}

test('the press token is one pixel', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    const shift = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--kxed-press-shift').trim())
    assert.equal(shift, '1px')
  })
})

test('toolbar summaries and pagination items move down one pixel and darken when pressed', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    await assertPressedAll(page, ['details.kxed-table-column-toggle > summary', 'details.kxed-table-filter-panel > summary', '.kxed-pagination-item:not([aria-current="page"]):not(:disabled)'], true)
  })
})

test('tabs and the alert close button move down one pixel when pressed', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    await assertPressedAll(page, ['.kxed-tab:not([aria-selected="true"]):not(:disabled)', '.kxed-alert-close'], true)
  })
})

test('the light filter trigger and the drawer close button move down one pixel when pressed', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    await page.getByRole('dialog', { name: 'Edit shipment' }).waitFor()
    await page.waitForFunction(() => !document.querySelector('.kxed-drawer.kxed-drawer-enter'))
    await assertPressedAll(page, ['.kxed-drawer .kxed-light-filter-trigger', '.kxed-drawer .kxed-close-button'], true)
  })
})

test('the light filter trigger shares the button weight 600 and line height 1', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    await page.getByRole('dialog', { name: 'Edit shipment' }).waitFor()
    const trigger = await page
      .locator('.kxed-drawer .kxed-light-filter-trigger')
      .first()
      .evaluate((element) => {
        const style = getComputedStyle(element)
        return { weight: style.fontWeight, lineHeight: parseFloat(style.lineHeight), fontSize: parseFloat(style.fontSize) }
      })
    assert.equal(trigger.weight, '600')
    assert.equal(trigger.lineHeight, trigger.fontSize)
  })
})

function assertUnpressed(name, { rest, hovered, pressed }) {
  assert.equal(pressed.shift - rest.shift, 0, `${name}: pressed shift`)
  assert.deepEqual([pressed.color, pressed.image], [hovered.color, hovered.image], `${name}: pressed look differs from hovered look`)
}

// 禁用与只读写在 label 里的 input 上：ToggleButtons、Chip、分段选项与 Transfer 行按下时不位移、不叠底；同组的可点项照常有反馈，ToggleButton 的叠底落在可见的 span 上。
test('disabled and readonly choice items give no press feedback while their enabled siblings do', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    const locked = [
      'input#frozen_view-1 + .kxed-segmented-item',
      'input#archived_view-1 + .kxed-segmented-item',
      'label.kxed-toggle-button:has(> input#draft_layout-1) > span',
      'label.kxed-toggle-button:has(> input#frozen_layout-0) > span',
      '.kxed-chip-single:has(> input#frozen_pinned) > .kxed-label',
      '.kxed-chip-single:has(> input#archived_pinned) > .kxed-field-title > .kxed-label',
      'label.kxed-chip-field:has(> input#draft_tags-1)',
      '.kxed-transfer-list li:has(input[value="lin"])',
    ]
    for (const selector of locked) {
      const locator = page.locator(selector).filter({ visible: true }).first()
      assert.equal(await locator.count(), 1, `${selector} is on the page`)
      assertUnpressed(selector, await press(page, locator))
    }
    await assertPressedAll(page, ['label.kxed-toggle-button:has(> input#draft_layout-0) > span', '.kxed-chip-single:has(> input#draft_pinned) > .kxed-field-title > .kxed-label', 'label.kxed-chip-field:has(> input#draft_tags-0)'], true)
    await assertPressedAll(page, ['.kxed-transfer-list li:has(input[value="ada"])'], false)
  })
})

test('menu items only darken when pressed', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.locator('.kxed-menu-trigger').first().click()
    await page.locator('.kxed-menu-panel .kxed-menu-item').first().waitFor()
    await assertPressedAll(page, ['.kxed-menu-panel .kxed-menu-item'], false)
  })
})

// 离开阶段的 class 只挂到过渡结束，用 MutationObserver 在挂上的那一刻读计算样式。
test('closing an alert collapses it on the ease-in curve', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    const alert = page.locator('.kxed-alert', { hasText: 'Closable alert' })
    await alert.locator('.kxed-alert-close').waitFor()
    const timing = await alert.evaluate(
      (root) =>
        new Promise((resolve) => {
          const observer = new MutationObserver(() => {
            if (!root.classList.contains('kxed-alert-leave')) return
            observer.disconnect()
            resolve(getComputedStyle(root).transitionTimingFunction)
          })
          observer.observe(root, { attributes: true, attributeFilter: ['class'] })
          root.querySelector('.kxed-alert-close').click()
        }),
    )
    const expected = await page.evaluate(() => {
      const probe = document.body.appendChild(document.createElement('span'))
      probe.style.transitionTimingFunction = 'var(--kxed-ease-in)'
      const curve = getComputedStyle(probe).transitionTimingFunction
      probe.remove()
      return curve
    })
    assert.deepEqual(
      timing.split('), ').map((curve) => curve.replace(/\)?$/, ')')),
      [expected, expected, expected],
    )
  })
})

test('the slider fill gradient mirrors under dir=rtl', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    const slider = page.locator('[data-livecell-field="draft_volume"] .kxed-slider-root.kxed-slider-filled')
    await slider.waitFor({ state: 'attached' })
    const measure = (value) =>
      slider.evaluate((element, dir) => {
        element.dir = dir
        const track = element.querySelector('.kxed-slider-track').getBoundingClientRect()
        const bar = element.querySelector('.kxed-slider-bar').getBoundingClientRect()
        return {
          direction: getComputedStyle(element).getPropertyValue('--kxed-slider-direction').trim(),
          leftGap: Math.abs(bar.left - track.left),
          rightGap: Math.abs(track.right - bar.right),
        }
      }, value)
    const ltr = await measure('ltr')
    const rtl = await measure('rtl')
    assert.equal(ltr.direction, 'to right')
    assert.equal(rtl.direction, 'to left')
    assert.ok(ltr.leftGap < 2 && ltr.rightGap > 10, `expected LTR bar anchored on left: ${JSON.stringify(ltr)}`)
    assert.ok(rtl.rightGap < 2 && rtl.leftGap > 10, `expected RTL bar anchored on right: ${JSON.stringify(rtl)}`)
  })
})
