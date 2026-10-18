import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// 跨组件的一致性：字段纵向间距、勾选框边长与开合动效都按 SDUI.md 设计系统的同一组 token，读的是计算样式。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 把 rem 写成的 token 换成像素；页面根字号即 1rem。
const tokenPixels = (page, token) =>
  page.evaluate((name) => {
    const root = getComputedStyle(document.documentElement)
    return parseFloat(root.getPropertyValue(name)) * parseFloat(root.fontSize)
  }, token)

test('fields stack 16px apart in sections, fieldsets, grids, tabs and resource forms', async () => {
  let checked = 0
  for (const path of ['/', '/widgets', '/editors', '/notes/create']) {
    await within(await open(browser, path, LIGHT), async (page) => {
      const expected = await tokenPixels(page, '--kxed-space-4')
      const result = await page.evaluate(() =>
        [...document.querySelectorAll('.kxed-section-body, .kxed-fieldset-body, .kxed-grid, .kxed-tab-panel, .kxed-resource-form')]
          .filter((element) => !element.closest('.kxed-section-compact') && [...element.children].filter((child) => child.matches('.kxed-field') && child.getClientRects().length > 0).length > 1)
          .map((element) => ({ name: element.className, gap: parseFloat(getComputedStyle(element).rowGap) })),
      )
      checked += result.length
      assert.deepEqual(
        result.filter(({ gap }) => gap !== expected),
        [],
        `${path}: field containers whose row gap is not ${expected}px`,
      )
    })
  }
  assert.ok(checked > 0, 'the foundation pages render at least one container with two fields')
})

test('every checkbox, radio, header select-all and tree checkbox is as wide as its --kxed-check-size', async () => {
  let checked = 0
  for (const path of ['/', '/users', '/plan', '/widgets', '/editors']) {
    await within(await open(browser, path, LIGHT), async (page) => {
      const boxes = await page.evaluate(() => {
        const rem = parseFloat(getComputedStyle(document.documentElement).fontSize)
        return (
          [...document.querySelectorAll('input.kxed-checkbox, input.kxed-radio, .kxed-table-select-all, .kxed-cascader-check, .kxed-tree-checkbox')]
            // 卡片式选项与 Rating 把原生控件视觉隐藏，只量画出来的方框。
            .filter((element) => element.getClientRects().length > 0 && getComputedStyle(element).opacity !== '0' && element.getBoundingClientRect().width > 1)
            .map((element) => ({
              name: element.className,
              width: element.getBoundingClientRect().width,
              size: parseFloat(getComputedStyle(element).getPropertyValue('--kxed-check-size')) * rem,
            }))
        )
      })
      checked += boxes.length
      assert.deepEqual(
        boxes.filter(({ width, size }) => Math.abs(width - size) > 0.5 || ![16, 20, 24].includes(size)),
        [],
        `${path}: check boxes off the 16/20/24 ladder`,
      )
    })
  }
  assert.ok(checked > 0, 'the foundation pages render at least one check box')
})

test('table column settings expand through the same height transition as Collapse', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    const panel = page.locator('details.kxed-table-column-toggle').first()
    const motion = await panel.evaluate((element) => {
      const content = getComputedStyle(element, '::details-content')
      return { property: content.transitionProperty, duration: content.transitionDuration }
    })
    assert.match(motion.property, /height/)
    assert.ok(
      motion.duration.split(',').some((value) => parseFloat(value) > 0),
      `duration ${motion.duration}`,
    )
    await panel.locator('summary').click()
    await page.waitForFunction(() => document.querySelector('details.kxed-table-column-toggle[open] > div')?.getBoundingClientRect().height > 0)
  })
})

// 关闭与读数在同一个 evaluate 里：离开阶段的 class 同步挂上，过渡远未结束时节点仍在、仍可见。
test('the unsaved-changes modal enters and leaves through the Modal stage classes', async () => {
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill('Draft kept on the page')
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    await page.locator('.kxed-resource-form-actions a[data-livecell-navigate]').click()
    const root = page.locator('#lc-livecell-leave')
    await root.waitFor()
    const entered = await root.evaluate((element) => ({ enter: element.classList.contains('kxed-modal-enter'), hidden: element.classList.contains('kxed-modal-hidden') }))
    assert.deepEqual(entered, { enter: true, hidden: false })
    // 进场过渡起步时就关闭，透明度还在 0，离场没有可走的过渡；先等进场走完。
    await root.evaluate((element) => Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished)))
    const midway = await page.evaluate(() => {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      const element = document.getElementById('lc-livecell-leave')
      return { leaving: element.classList.contains('kxed-modal-leave'), visible: element.getClientRects().length > 0, inert: element.inert }
    })
    assert.deepEqual(midway, { leaving: true, visible: true, inert: true })
    await root.waitFor({ state: 'detached' })
  })
})
