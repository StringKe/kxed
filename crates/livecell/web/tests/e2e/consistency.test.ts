import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { MODES, launch, open, within } from './support'

// 跨组件的一致性：字段纵向间距、勾选框边长与开合动效都按 SDUI.md 设计系统的同一组 token，读的是计算样式。
const [LIGHT] = MODES
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 把 rem 写成的 token 换成像素；页面根字号即 1rem。
const tokenPixels = (page: Page, token: string) =>
  page.evaluate((name) => {
    const root = getComputedStyle(document.documentElement)
    return parseFloat(root.getPropertyValue(name)) * parseFloat(root.fontSize)
  }, token)

it('区块、字段组、栅格、页签与资源表单里的字段纵向间距是 24px', async () => {
  let checked = 0
  for (const path of ['/', '/widgets', '/editors', '/notes/create']) {
    await within(await open(browser, path, LIGHT), async (page) => {
      const expected = await tokenPixels(page, '--kxed-form-row-gap')
      const result = await page.evaluate(() =>
        [...document.querySelectorAll('.kxed-section-body, .kxed-fieldset-body, .kxed-grid, .kxed-tab-panel, .kxed-resource-form')]
          .filter((element) => !element.closest('.kxed-section-compact') && [...element.children].filter((child) => child.matches('.kxed-field') && child.getClientRects().length > 0).length > 1)
          .map((element) => ({ name: element.className, gap: parseFloat(getComputedStyle(element).rowGap) })),
      )
      checked += result.length
      expect(
        result.filter(({ gap }) => gap !== expected),
        `${path}: 行距不是 ${expected}px 的字段容器`,
      ).toStrictEqual([])
    })
  }
  expect(checked > 0, 'foundation 页面至少渲染一个含两个字段的容器').toBeTruthy()
})

it('复选框、单选框、表头全选框与树复选框的宽度都等于各自的 --kxed-check-size', async () => {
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
      expect(
        boxes.filter(({ width, size }) => Math.abs(width - size) > 0.5 || ![16, 20, 24].includes(size)),
        `${path}: 不在 16/20/24 阶梯上的勾选框`,
      ).toStrictEqual([])
    })
  }
  expect(checked > 0, 'foundation 页面至少渲染一个勾选框').toBeTruthy()
})

// 工具条这一行上的控件；收起的筛选与列设置面板里的控件不在这一行上。
const toolbarControls = (page: Page, scope: string) =>
  page.evaluate(
    (scope) =>
      [...document.querySelectorAll(`${scope} .kxed-table-toolbar`)].map((toolbar) =>
        [...toolbar.querySelectorAll('.kxed-table-search, details.kxed-table-column-toggle, details.kxed-table-filter-panel, .kxed-light-filter-trigger, .kxed-select-trigger, .kxed-button:not([data-kxed-size])')]
          .filter((element) => element.getClientRects().length > 0 && !window.defined(element.parentElement).closest('details:not([open])'))
          .map((element) => ({ name: element.className, height: Math.round(element.getBoundingClientRect().height), size: element.closest('[data-kxed-size]')?.getAttribute('data-kxed-size') ?? null })),
      ),
    scope,
  )

it('同一表格工具条里的搜索、筛选、设置入口与按钮等高', async () => {
  let checked = 0
  for (const path of ['/users', '/overlays', '/notes']) {
    await within(await open(browser, path, LIGHT), async (page) => {
      const toolbars = await toolbarControls(page, 'body')
      for (const controls of toolbars.filter((controls) => controls.length > 1)) {
        checked += 1
        const head = defined(controls[0], '首个工具条控件')
        expect(
          controls.filter(({ height }) => height !== head.height),
          `${path}: 与 ${head.name}（${head.height}px）不等高的工具条控件`,
        ).toStrictEqual([])
      }
    })
  }
  expect(checked > 0, 'foundation 页面至少渲染一条含两个控件的工具条').toBeTruthy()
})

// 尺寸表里与按钮同一行的工具条入口（按钮、筛选与列设置 summary、LightFilter 触发器）字重 600、行高 1；
// details 的字重在 summary 上，`line-height: 1` 的计算值是与字号相同的像素。
it('工具条里的按钮、筛选与设置 summary、LightFilter 触发键统一字重 600、行高 1', async () => {
  let checked = 0
  for (const path of ['/users', '/overlays', '/notes']) {
    await within(await open(browser, path, LIGHT), async (page) => {
      const entries = await page.evaluate(() =>
        [...document.querySelectorAll('.kxed-table-toolbar')].flatMap((toolbar) =>
          [...toolbar.querySelectorAll('details.kxed-table-column-toggle, details.kxed-table-filter-panel, .kxed-light-filter-trigger, .kxed-button:not([data-kxed-size])')]
            .filter((element) => element.getClientRects().length > 0 && !window.defined(element.parentElement).closest('details:not([open])'))
            .map((element) => {
              const text = element.matches('details') ? window.element(':scope > summary', element) : element
              const style = getComputedStyle(text)
              return { name: element.className, weight: style.fontWeight, lineHeight: parseFloat(style.lineHeight), fontSize: parseFloat(style.fontSize) }
            }),
        ),
      )
      checked += entries.length
      expect(
        entries.filter(({ weight, lineHeight, fontSize }) => weight !== '600' || lineHeight !== fontSize),
        `${path}: 字重不是 600 或行高不是 1 的工具条入口`,
      ).toStrictEqual([])
    })
  }
  expect(checked > 0, 'foundation 页面至少渲染一个工具条入口').toBeTruthy()
})

// Drawer 的宽度档位是 data-kxed-overlay-size，不是控件档位：面板里的控件读到的 --kxed-input-height 与页面相同。
it('lg 抽屉的宽度档位不传给里面的控件', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    await page.getByRole('dialog', { name: 'Edit shipment' }).waitFor()
    const seen = await page.evaluate(() => {
      const drawer = window.element('.kxed-drawer')
      const read = (element: Element) => getComputedStyle(element).getPropertyValue('--kxed-input-height').trim()
      return { overlay: drawer.getAttribute('data-kxed-overlay-size'), size: drawer.getAttribute('data-kxed-size'), body: read(window.element('.kxed-drawer-body', drawer)), page: read(document.body) }
    })
    expect(seen).toStrictEqual({ overlay: 'lg', size: null, body: seen.page, page: seen.page })
  })
})

// 第二道防线在像素上：lg Drawer 里表格工具条的搜索、筛选、列设置与按钮都是页面的控件高度，没有一个读到档位。
it('lg 抽屉里的表格工具条保持页面的控件高度', async () => {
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
    expect(toolbars.length > 0, '发货抽屉渲染出含两个控件的表格工具条').toBeTruthy()
    for (const controls of toolbars) {
      expect(
        controls.filter(({ height, size }) => height !== expected || size !== null),
        `抽屉工具条里偏离页面控件高度 ${expected}px 或处于 data-kxed-size 之下的控件`,
      ).toStrictEqual([])
    }
  })
})

it('表格列设置展开时走与 Collapse 相同的高度过渡', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    const panel = page.locator('details.kxed-table-column-toggle').first()
    const motion = await panel.evaluate((element) => {
      const content = getComputedStyle(element, '::details-content')
      return { property: content.transitionProperty, duration: content.transitionDuration }
    })
    expect(motion.property).toMatch(/height/)
    expect(
      motion.duration.split(',').some((value) => parseFloat(value) > 0),
      `duration ${motion.duration}`,
    ).toBeTruthy()
    await panel.locator('summary').click()
    await page.waitForFunction(() => (document.querySelector('details.kxed-table-column-toggle[open] > div')?.getBoundingClientRect().height ?? 0) > 0)
  })
})

// 关闭与读数在同一个 evaluate 里：离开阶段的 class 同步挂上，过渡远未结束时节点仍在、仍可见。
it('未保存提示弹窗经弹窗的阶段 class 进场与离场', async () => {
  await within(await open(browser, '/notes/create', LIGHT), async (page) => {
    await page.locator('#title').fill('Draft kept on the page')
    await page.waitForSelector('.kxed-resource-form[data-kxed-unsaved]')
    await page.locator('.kxed-resource-form-actions a[data-livecell-navigate]').click()
    const root = page.locator('#lc-livecell-leave')
    await root.waitFor()
    const entered = await root.evaluate((element) => ({ enter: element.classList.contains('kxed-modal-enter'), hidden: element.classList.contains('kxed-modal-hidden') }))
    expect(entered).toStrictEqual({ enter: true, hidden: false })
    // 进场过渡起步时就关闭，透明度还在 0，离场没有可走的过渡；先等进场走完。
    await root.evaluate((element) => Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished)))
    const midway = await page.evaluate(() => {
      ;(window.defined(document.activeElement) as HTMLElement).click()
      const element = window.element('#lc-livecell-leave')
      return { leaving: element.classList.contains('kxed-modal-leave'), visible: element.getClientRects().length > 0, inert: element.inert }
    })
    expect(midway).toStrictEqual({ leaving: true, visible: true, inert: true })
    await root.waitFor({ state: 'detached' })
  })
})
