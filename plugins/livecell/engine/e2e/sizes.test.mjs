import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// /sizes 上每个接受 Size 的展示组件按 xs、sm、md、lg 各渲染一遍：量出实际尺寸，xs 不大于 sm，sm、md、lg 逐档变大。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 每个组件量哪个元素的哪一维：线型进度量轨道高度，Descriptions 量条目行距，菜单面板收起时量菜单项的计算 min-height，其余量自身盒子。
const MEASURES = [
  ['tabs', '.kxed-tab', 'height'],
  ['collapse', '.kxed-collapse-header', 'height'],
  ['menu', '.kxed-menu-panel .kxed-menu-item', 'min-height'],
  ['badge', '.kxed-badge', 'height'],
  ['tag', '.kxed-tag', 'height'],
  ['avatar', '.kxed-avatar', 'width'],
  ['spin', '.kxed-spin-dot', 'width'],
  ['progress-line', '.kxed-progress-track', 'height'],
  ['progress-circle', '.kxed-progress', 'width'],
  ['progress-dashboard', '.kxed-progress', 'width'],
  ['ring', '.kxed-ring-progress', 'width'],
  ['descriptions', '.kxed-infolist', 'row-gap'],
]

test('every sized display component keeps xs no larger than sm and grows from sm to md to lg', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    for (const [component, selector, dimension] of MEASURES) {
      const tiers = {}
      for (const tier of ['xs', 'sm', 'md', 'lg']) {
        tiers[tier] = await page
          .locator(`[data-size-sample="${component}-${tier}"] ${selector}`)
          .first()
          .evaluate((element, name) => {
            // Spin 的点在旋转，外接盒随角度变化，先取消动画再量。
            for (const animation of element.getAnimations({ subtree: true })) animation.cancel()
            if (name === 'row-gap') return Number.parseFloat(getComputedStyle(element).rowGap)
            if (name === 'min-height') return Number.parseFloat(getComputedStyle(element).minHeight)
            return element.getBoundingClientRect()[name]
          }, dimension)
      }
      const summary = `${component} ${dimension}: ${JSON.stringify(tiers)}`
      assert.ok(tiers.xs > 0, summary)
      assert.ok(tiers.xs <= tiers.sm, summary)
      assert.ok(tiers.sm < tiers.md, summary)
      assert.ok(tiers.md < tiers.lg, summary)
    }
  })
})

// Panel 顶栏同一行的控件取同一档：折叠键、租户切换、用户菜单与主题切换的外框等高。
test('every control in the panel topbar row has the same height', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const heights = await page.evaluate(() => Object.fromEntries(['.kxed-panel-toggle', '.kxed-tenant-switcher-trigger', '.kxed-user-menu-trigger', '.kxed-theme-switch'].map((selector) => [selector, document.querySelector(`.kxed-panel-topbar ${selector}`)?.getBoundingClientRect().height])))
    const values = Object.values(heights)
    assert.ok(
      values.every((height) => height > 0),
      JSON.stringify(heights),
    )
    assert.equal(new Set(values.map(Math.round)).size, 1, JSON.stringify(heights))
  })
})

// 忙碌旋转指示的边长随按钮尺寸取档：xs 与 sm 同档，sm、md、lg 逐档变大。
test('the busy button spinner grows with the button size', async () => {
  await within(await open(browser, '/sizes', LIGHT), async (page) => {
    const spinners = await page.evaluate(() =>
      Object.fromEntries(
        ['xs', 'sm', 'md', 'lg'].map((tier) => {
          const button = document.body.appendChild(document.createElement('button'))
          button.className = 'kxed-button'
          button.dataset.kxedSize = tier
          button.setAttribute('aria-busy', 'true')
          const height = Number.parseFloat(getComputedStyle(button, '::before').height)
          button.remove()
          return [tier, height]
        }),
      ),
    )
    const summary = JSON.stringify(spinners)
    assert.ok(spinners.xs > 0, summary)
    assert.equal(spinners.xs, spinners.sm, summary)
    assert.ok(spinners.sm < spinners.md, summary)
    assert.ok(spinners.md < spinners.lg, summary)
  })
})
