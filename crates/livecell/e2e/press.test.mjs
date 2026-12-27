import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// 按下反馈读真实指针：悬停、按下鼠标键，再读计算样式。照 Mantine 的全局 active 类，按钮、关闭键与分页控件下移 --kxed-press-shift（1px），其余可点项不位移；按下都不换底色。Alert 离开阶段的收拢曲线是 --kxed-ease-in。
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
  assert.deepEqual([pressed.color, pressed.image], [hovered.color, hovered.image], `${name}: pressed look differs from hovered look`)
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

test('toolbar summaries and every pagination item, the current page included, move down one pixel when pressed', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    await assertPressedAll(page, ['details.kxed-table-column-toggle > summary', '.kxed-bar-filter-actions > .kxed-button', '.kxed-pagination-item:not([aria-current="page"]):not(:disabled)', '.kxed-pagination-item[aria-current="page"]'], true)
  })
})

test('the alert close button moves down one pixel when pressed while tabs stay put', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    await assertPressedAll(page, ['.kxed-alert-close'], true)
    await assertPressedAll(page, ['.kxed-tab:not([aria-selected="true"]):not(:disabled)'], false)
  })
})

test('the drawer close button moves down one pixel when pressed while the light filter trigger stays put', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    await page.getByRole('dialog', { name: 'Edit shipment' }).waitFor()
    await page.waitForFunction(() => !document.querySelector('.kxed-drawer.kxed-drawer-enter'))
    await assertPressedAll(page, ['.kxed-drawer .kxed-close-button'], true)
    await assertPressedAll(page, ['.kxed-drawer .kxed-light-filter-trigger'], false)
  })
})

// 触发键是「标签：取值」的筛选条目，按设计用常规字重，不跟按钮的 600；行高仍为 1。
test('the light filter trigger uses the regular weight and line height 1', async () => {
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
    assert.equal(trigger.weight, '400')
    assert.equal(trigger.lineHeight, trigger.fontSize)
  })
})

// ToggleButtons、Chip、分段选项与 Transfer 行在 Mantine 里没有按下反馈：可点、禁用与只读的都不位移、不换底。
test('choice items give no press feedback whether enabled, disabled or readonly', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    await assertPressedAll(
      page,
      [
        'input#frozen_view-1 + .kxed-segmented-item',
        'input#archived_view-1 + .kxed-segmented-item',
        'label.kxed-toggle-button:has(> input#draft_layout-0) > span',
        'label.kxed-toggle-button:has(> input#draft_layout-1) > span',
        'label.kxed-toggle-button:has(> input#frozen_layout-0) > span',
        '.kxed-chip-single:has(> input#draft_pinned) > .kxed-field-title > .kxed-label',
        '.kxed-chip-single:has(> input#frozen_pinned) > .kxed-label',
        '.kxed-chip-single:has(> input#archived_pinned) > .kxed-field-title > .kxed-label',
        'label.kxed-chip-field:has(> input#draft_tags-0)',
        'label.kxed-chip-field:has(> input#draft_tags-1)',
        '.kxed-transfer-list li:has(input[value="ada"])',
        '.kxed-transfer-list li:has(input[value="lin"])',
      ],
      false,
    )
  })
})

test('menu items keep their hover look when pressed', async () => {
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
        const trackElement = element.querySelector('.kxed-slider-track')
        const track = trackElement.getBoundingClientRect()
        const bar = element.querySelector('.kxed-slider-bar').getBoundingClientRect()
        // 底轨向两端各伸出一个轨道高（与轨道外边距同值），填充条从伸出后的端点起算。
        const inset = parseFloat(getComputedStyle(trackElement).marginLeft)
        return {
          direction: getComputedStyle(element).getPropertyValue('--kxed-slider-direction').trim(),
          leftGap: Math.abs(bar.left - (track.left - inset)),
          rightGap: Math.abs(track.right + inset - bar.right),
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
