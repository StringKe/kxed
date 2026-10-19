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

// 每个组件量哪个元素的哪一维：线型进度量轨道高度，Descriptions 量条目行距，其余量自身盒子。
const MEASURES = [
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
