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

// 工具条这一行上的控件；收起的筛选与列设置面板里的控件不在这一行上。
const toolbarControls = (page, scope) =>
  page.evaluate(
    (scope) =>
      [...document.querySelectorAll(`${scope} .kxed-table-toolbar`)].map((toolbar) =>
        [...toolbar.querySelectorAll('.kxed-table-search, details.kxed-table-column-toggle, details.kxed-table-filter-panel, .kxed-light-filter-trigger, .kxed-select-trigger, .kxed-button:not([data-kxed-size])')]
          .filter((element) => element.getClientRects().length > 0 && !element.parentElement.closest('details:not([open])'))
          .map((element) => ({ name: element.className, height: Math.round(element.getBoundingClientRect().height), size: element.closest('[data-kxed-size]')?.getAttribute('data-kxed-size') ?? null })),
      ),
    scope,
  )

test('search, filter and settings entries and buttons in one table toolbar are equally tall', async () => {
  let checked = 0
  for (const path of ['/users', '/overlays', '/notes']) {
    await within(await open(browser, path, LIGHT), async (page) => {
      const toolbars = await toolbarControls(page, 'body')
      for (const controls of toolbars.filter((controls) => controls.length > 1)) {
        checked += 1
        assert.deepEqual(
          controls.filter(({ height }) => height !== controls[0].height),
          [],
          `${path}: toolbar controls differ from ${controls[0].name} at ${controls[0].height}px`,
        )
      }
    })
  }
  assert.ok(checked > 0, 'the foundation pages render at least one toolbar with two controls')
})

// 尺寸表里与按钮同一行的工具条入口（按钮、筛选与列设置 summary、LightFilter 触发器）字重 600、行高 1；
// details 的字重在 summary 上，`line-height: 1` 的计算值是与字号相同的像素。
test('buttons, filter and settings summaries and light filter triggers in a toolbar share weight 600 and line height 1', async () => {
  let checked = 0
  for (const path of ['/users', '/overlays', '/notes']) {
    await within(await open(browser, path, LIGHT), async (page) => {
      const entries = await page.evaluate(() =>
        [...document.querySelectorAll('.kxed-table-toolbar')].flatMap((toolbar) =>
          [...toolbar.querySelectorAll('details.kxed-table-column-toggle, details.kxed-table-filter-panel, .kxed-light-filter-trigger, .kxed-button:not([data-kxed-size])')]
            .filter((element) => element.getClientRects().length > 0 && !element.parentElement.closest('details:not([open])'))
            .map((element) => {
              const text = element.matches('details') ? element.querySelector(':scope > summary') : element
              const style = getComputedStyle(text)
              return { name: element.className, weight: style.fontWeight, lineHeight: parseFloat(style.lineHeight), fontSize: parseFloat(style.fontSize) }
            }),
        ),
      )
      checked += entries.length
      assert.deepEqual(
        entries.filter(({ weight, lineHeight, fontSize }) => weight !== '600' || lineHeight !== fontSize),
        [],
        `${path}: toolbar entries off weight 600 or line height 1`,
      )
    })
  }
  assert.ok(checked > 0, 'the foundation pages render at least one toolbar entry')
})

// Drawer 的宽度档位是 data-kxed-overlay-size，不是控件档位：面板里的控件读到的 --kxed-input-height 与页面相同。
test('a large drawer does not pass its width size to the controls inside it', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    await page.getByRole('dialog', { name: 'Edit shipment' }).waitFor()
    const seen = await page.evaluate(() => {
      const drawer = document.querySelector('.kxed-drawer')
      const read = (element) => getComputedStyle(element).getPropertyValue('--kxed-input-height').trim()
      return { overlay: drawer.getAttribute('data-kxed-overlay-size'), size: drawer.getAttribute('data-kxed-size'), body: read(drawer.querySelector('.kxed-drawer-body')), page: read(document.body) }
    })
    assert.deepEqual(seen, { overlay: 'lg', size: null, body: seen.page, page: seen.page })
  })
})

// 第二道防线在像素上：lg Drawer 里表格工具条的搜索、筛选、列设置与按钮都是页面的控件高度，没有一个读到档位。
test('a table toolbar inside a large drawer keeps the page control height', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    await page.getByRole('dialog', { name: 'Edit shipment' }).waitFor()
    await page.waitForFunction(() => !document.querySelector('.kxed-drawer.kxed-drawer-enter'))
    const expected = await page.evaluate(() => {
      const probe = document.body.appendChild(document.createElement('div'))
      probe.style.height = 'var(--kxed-input-height)'
      const height = Math.round(probe.getBoundingClientRect().height)
      probe.remove()
      return height
    })
    const toolbars = (await toolbarControls(page, '.kxed-drawer')).filter((controls) => controls.length > 1)
    assert.ok(toolbars.length > 0, 'the shipment drawer renders a table toolbar with two controls')
    for (const controls of toolbars) {
      assert.deepEqual(
        controls.filter(({ height, size }) => height !== expected || size !== null),
        [],
        `drawer toolbar controls off the ${expected}px page control height or under a data-kxed-size`,
      )
    }
  })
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
