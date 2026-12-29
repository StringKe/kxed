import type { Browser, Locator, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { MODES, launch, open, within } from './support'

// 按下反馈读真实指针：悬停、按下鼠标键，再读计算样式。照 Mantine 的全局 active 类，按钮、关闭键与分页控件下移 --kxed-press-shift（1px），其余可点项不位移；按下都不换底色。Alert 离开阶段的收拢曲线是 --kxed-ease-in。
const [LIGHT] = MODES
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const snapshot = (element: Element) => {
  const style = getComputedStyle(element)
  return { shift: new DOMMatrix(style.transform === 'none' ? undefined : style.transform).f, color: style.backgroundColor, image: style.backgroundImage, transition: style.transitionProperty.split(', ') }
}

const settled = (element: Element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished))

// 鼠标键在控件外松开，不触发点击。
async function press(page: Page, locator: Locator) {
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

function expectPressed(name: string, { rest, hovered, pressed }: Awaited<ReturnType<typeof press>>, shifts: boolean) {
  expect(pressed.shift - rest.shift, `${name}：按下时的位移`).toBe(shifts ? 1 : 0)
  if (shifts) expect(rest.transition.includes('transform'), `${name}：静止时的 transition ${rest.transition.join()} 不含 transform`).toBeTruthy()
  expect([pressed.color, pressed.image], `${name}：按下时的底色与悬停时不同`).toStrictEqual([hovered.color, hovered.image])
}

async function expectPressedAll(page: Page, selectors: string[], shifts: boolean) {
  for (const selector of selectors) {
    const locator = page.locator(selector).filter({ visible: true }).first()
    expect(await locator.count(), `页面上应有 ${selector}`).toBe(1)
    expectPressed(selector, await press(page, locator), shifts)
  }
}

it('--kxed-press-shift 为 1px', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    const shift = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--kxed-press-shift').trim())
    expect(shift).toBe('1px')
  })
})

it('按下工具栏按钮与任一分页项（包括当前页）时下移 1px', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    await expectPressedAll(page, ['details.kxed-table-column-toggle > summary', '.kxed-bar-filter-actions > .kxed-button', '.kxed-pagination-item:not([aria-current="page"]):not(:disabled)', '.kxed-pagination-item[aria-current="page"]'], true)
  })
})

it('按下提示条的关闭按钮时下移 1px，按下页签时不位移', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    await expectPressedAll(page, ['.kxed-alert-close'], true)
    await expectPressedAll(page, ['.kxed-tab:not([aria-selected="true"]):not(:disabled)'], false)
  })
})

it('按下抽屉的关闭按钮时下移 1px，按下轻量筛选触发键时不位移', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    await page.getByRole('dialog', { name: 'Edit shipment' }).waitFor()
    await page.waitForFunction(() => !document.querySelector('.kxed-drawer.kxed-drawer-enter'))
    await expectPressedAll(page, ['.kxed-drawer .kxed-close-button'], true)
    await expectPressedAll(page, ['.kxed-drawer .kxed-light-filter-trigger'], false)
  })
})

// 触发键是「标签：取值」的筛选条目，按设计用常规字重，不跟按钮的 600；行高仍为 1。
it('轻量筛选触发键用常规字重，行高为 1', async () => {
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
    expect(trigger.weight).toBe('400')
    expect(trigger.lineHeight).toBe(trigger.fontSize)
  })
})

// ToggleButtons、Chip、分段选项与 Transfer 行在 Mantine 里没有按下反馈：可点、禁用与只读的都不位移、不换底。
it('选项类控件按下时没有反馈，可用、禁用与只读都一样', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    await expectPressedAll(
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

it('按下菜单项时保持悬停时的样子', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.locator('.kxed-menu-trigger').first().click()
    await page.locator('.kxed-menu-panel .kxed-menu-item').first().waitFor()
    await expectPressedAll(page, ['.kxed-menu-panel .kxed-menu-item'], false)
  })
})

// 离开阶段的 class 只挂到过渡结束，用 MutationObserver 在挂上的那一刻读计算样式。
it('关闭提示条时按 ease-in 曲线收拢', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    const alert = page.locator('.kxed-alert', { hasText: 'Closable alert' })
    await alert.locator('.kxed-alert-close').waitFor()
    const timing = await alert.evaluate(
      (root) =>
        new Promise<string>((resolve) => {
          const observer = new MutationObserver(() => {
            if (!root.classList.contains('kxed-alert-leave')) return
            observer.disconnect()
            resolve(getComputedStyle(root).transitionTimingFunction)
          })
          observer.observe(root, { attributes: true, attributeFilter: ['class'] })
          window.element('.kxed-alert-close', root).click()
        }),
    )
    const expected = await page.evaluate(() => {
      const probe = document.body.appendChild(document.createElement('span'))
      probe.style.transitionTimingFunction = 'var(--kxed-ease-in)'
      const curve = getComputedStyle(probe).transitionTimingFunction
      probe.remove()
      return curve
    })
    expect(timing.split('), ').map((curve) => curve.replace(/\)?$/, ')'))).toStrictEqual([expected, expected, expected])
  })
})

it('dir=rtl 时滑块的填充条左右镜像', async () => {
  await within(await open(browser, '/components', LIGHT), async (page) => {
    const slider = page.locator('[data-livecell-field="draft_volume"] .kxed-slider-root.kxed-slider-filled')
    await slider.waitFor({ state: 'attached' })
    const measure = (value: string) =>
      slider.evaluate((element: HTMLElement, dir) => {
        element.dir = dir
        const trackElement = window.element('.kxed-slider-track', element)
        const track = trackElement.getBoundingClientRect()
        const bar = window.element('.kxed-slider-bar', element).getBoundingClientRect()
        // 底轨向两端各伸出一个轨道高（与轨道外边距同值），填充条从伸出后的端点起算。
        const inset = parseFloat(getComputedStyle(trackElement).marginLeft)
        return {
          leftGap: Math.abs(bar.left - (track.left - inset)),
          rightGap: Math.abs(track.right + inset - bar.right),
        }
      }, value)
    const ltr = await measure('ltr')
    const rtl = await measure('rtl')
    expect(ltr.leftGap < 2 && ltr.rightGap > 10, `LTR 的填充条应从左端起算：${JSON.stringify(ltr)}`).toBeTruthy()
    expect(rtl.rightGap < 2 && rtl.leftGap > 10, `RTL 的填充条应从右端起算：${JSON.stringify(rtl)}`).toBeTruthy()
  })
})
