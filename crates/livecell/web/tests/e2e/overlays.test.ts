import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Locator, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { MODES, expectAccessible, launch, open, sentMessage, within } from './support'

// / 页上的 Modal（Save profile）与 ActionGroup 渲染出的 Menu（Record actions）：开合走 x-transition 的阶段 class，Modal 的层级取 --kxed-z-overlay，锚点浮层在浏览器顶层；within 在每条用例末尾断言整页没有脚本错误与 CSP 违规。
const [LIGHT] = MODES
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const zToken = (page: Page, name: string) => page.evaluate((token) => getComputedStyle(document.documentElement).getPropertyValue(token).trim(), name)
const zIndex = (locator: Locator) => locator.evaluate((element) => getComputedStyle(element).zIndex)
const inTopLayer = (locator: Locator) => locator.evaluate((element) => element.matches(':popover-open'))

// 关闭与读数在同一个 evaluate 里：Escape 之后 x-show 在 microtask 里挂上离开 class，一个 task 之后过渡还没结束。
function escapeMidway(page: Page, selector: string, leaveClass: string) {
  return page.evaluate(
    async ([target, name]: readonly [string, string]) => {
      window.defined(document.activeElement).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      await new Promise((resolve) => setTimeout(resolve, 0))
      const element = window.element(target)
      return { leaving: element.classList.contains(name), visible: element.getClientRects().length > 0 }
    },
    [selector, leaveClass] as const,
  )
}

it('弹窗打开在页面之上，关闭时经过离场阶段', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const dialog = page.getByRole('dialog', { name: 'Save profile' })
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await dialog.waitFor()
    const root = '.kxed-modal:has(> [aria-labelledby="kxed-modal-save-heading"])'
    expect(await zIndex(page.locator(root))).toBe(await zToken(page, '--kxed-z-overlay'))
    expect(await escapeMidway(page, root, 'kxed-modal-leave')).toStrictEqual({ leaving: true, visible: true })
    await dialog.waitFor({ state: 'hidden' })
  })
})

it('375px 视口下弹窗不超出视口', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.setViewportSize({ width: 375, height: 812 })
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    const panel = page.locator('.kxed-modal-panel[aria-labelledby="kxed-modal-save-heading"]')
    await panel.waitFor()
    const box = await panel.evaluate(async (element) => {
      await Promise.allSettled(element.getAnimations().map((animation) => animation.finished))
      const { left, right } = element.getBoundingClientRect()
      return { left, right, viewport: document.documentElement.clientWidth }
    })
    expect(box.left >= 0 && box.right <= box.viewport, `弹窗横跨 ${box.left}..${box.right}，视口宽 ${box.viewport}`).toBeTruthy()
  })
})

it('ActionGroup 菜单打开在页面之上，从菜单项打开的弹窗盖在最上，菜单经过离场阶段关闭', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const trigger = page.getByRole('button', { name: 'Record actions' })
    const menu = page.locator('[role=menu][aria-labelledby]', { has: page.getByRole('menuitem') }).first()
    await trigger.click()
    await menu.waitFor()
    expect(await inTopLayer(menu)).toBe(true)
    const rows = await page.getByRole('menuitem').evaluateAll((items: HTMLElement[]) => items.filter((item) => item.getClientRects().length > 0).map((item) => item.offsetHeight))
    expect(rows.length > 0 && rows.every((height) => height === rows[0]), `菜单各行等高: ${rows.join()}`).toBeTruthy()
    expect(await escapeMidway(page, '.kxed-menu-panel[role=menu]', 'kxed-motion-pop-leave')).toStrictEqual({ leaving: true, visible: true })
    await menu.waitFor({ state: 'hidden' })

    await trigger.click()
    await page.getByRole('menuitem', { name: 'Edit' }).click()
    const dialog = page.getByRole('dialog', { name: 'Edit profile' })
    await dialog.waitFor()
    const hit = await dialog.evaluate((element) => {
      const box = element.getBoundingClientRect()
      return element.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2))
    })
    expect(hit, '从菜单项打开的弹窗没有被菜单盖住或裁切').toBe(true)
    await expectAccessible(page)
  })
})

// calc 里类型不合的声明会在计算值阶段整条失效，内边距退回 0；这里用 token 解析出的像素值核对实际几何。
const tokenLengths = (page: Page, names: string[]) =>
  page.evaluate(
    (tokens) =>
      tokens.map((name) => {
        const probe = document.createElement('div')
        probe.style.cssText = `position:absolute;visibility:hidden;width:var(${name})`
        document.body.append(probe)
        const width = probe.getBoundingClientRect().width
        probe.remove()
        return width
      }),
    names,
  )

it('菜单项与分组标题的内边距等于由 token 推出的值', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Page links' }).click()
    const panel = page.locator('.kxed-menu-panel', { has: page.locator('.kxed-menu-heading') })
    await panel.waitFor()
    const lengths = await tokenLengths(page, ['--kxed-space-3', '--kxed-row-height-dense', '--kxed-line-box-sm', '--kxed-line-box-xs'])
    const [space, dense, boxSm, boxXs] = [defined(lengths[0]), defined(lengths[1]), defined(lengths[2]), defined(lengths[3])]
    const paddings = (selector: string) =>
      panel
        .locator(selector)
        .first()
        .evaluate((element) => {
          const style = getComputedStyle(element)
          return [parseFloat(style.paddingInlineStart), parseFloat(style.paddingBlockStart), parseFloat(style.paddingBlockEnd)] as const
        })
    const expectNear = (actual: number, expected: number, label: string) => expect(Math.abs(actual - expected) < 0.5, `${label}: ${actual} vs ${expected}`).toBeTruthy()
    const [itemStart, itemTop, itemBottom] = await paddings('.kxed-menu-item')
    expectNear(itemStart, space, 'menu item padding-inline-start')
    expectNear(itemTop, (dense - boxSm) / 2, 'menu item padding-block-start')
    expectNear(itemBottom, (dense - boxSm) / 2, 'menu item padding-block-end')
    const [headingStart, headingTop, headingBottom] = await paddings('.kxed-menu-heading')
    expectNear(headingStart, space, 'menu heading padding-inline-start')
    expectNear(headingTop, (dense - boxXs) / 2, 'menu heading padding-block-start')
    expectNear(headingBottom, (dense - boxXs) / 2, 'menu heading padding-block-end')
  })
})

// 禁用的 Link 菜单项没有 href：点击不导航，方向键漫游跳过它，外观取禁用色与 not-allowed 光标。
it('禁用的链接菜单项被方向键跳过，点击不导航', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Page links' }).click()
    const users = page.getByRole('menuitem', { name: 'Users' })
    const archive = page.getByRole('menuitem', { name: 'Archive' })
    await archive.waitFor()
    expect(await archive.getAttribute('href')).toBe(null)
    expect(await archive.getAttribute('aria-disabled')).toBe('true')
    expect(await archive.evaluate((element) => getComputedStyle(element).cursor)).toBe('not-allowed')
    await users.focus()
    await page.keyboard.press('ArrowDown')
    expect(await page.evaluate(() => document.activeElement?.textContent?.trim())).toBe('Users')
    const before = page.url()
    await archive.click({ force: true })
    expect(page.url()).toBe(before)
  })
})

// 建议浮层比 Modal 面板的剩余高度长：面板裁切时下沿两角落在遮罩上，而不是浮层里。
it('弹窗底部的建议浮层完整显示', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Record actions' }).click()
    await page.getByRole('menuitem', { name: 'Edit' }).click()
    const dialog = page.getByRole('dialog', { name: 'Edit profile' })
    await dialog.waitFor()
    // 打开时面板在可见后的某一帧取得焦点，先等它落下，否则会抢走下面给输入框的焦点和方向键。
    await page.waitForFunction(() => document.activeElement?.closest('[role=dialog]') && !document.querySelector('.kxed-modal-enter'))
    const input = dialog.getByRole('combobox', { name: 'Country' })
    await input.focus()
    await input.press('ArrowDown')
    const popup = dialog.locator('.kxed-picker-popup')
    await popup.getByRole('option', { name: 'Germany' }).waitFor()
    expect(await wholeOutside(popup, '.kxed-modal-panel', 'bottom'), '浮层伸出面板边缘，四角命中的都是浮层自己').toStrictEqual(WHOLE)
  })
})

// /overlays 页：浮层伸出所在容器的哪条边由 edge 指定，四角离边 INSET 取点，命中的必须是浮层自己。
// 浮层圆角 8px，角上的点距圆心 (8 - INSET) × √2，须小于 8 才落在圆弧内，所以 INSET 至少 3；圆角再变时按此重算。
const INSET = 3
function wholeOutside(locator: Locator, container: string, edge: string) {
  return locator.evaluate(
    async (element, [selector, side, inset]: readonly [string, string, number]) => {
      await Promise.allSettled(element.getAnimations().map((animation) => animation.finished))
      await new Promise((resolve) => requestAnimationFrame(resolve))
      const box = element.getBoundingClientRect()
      const outer = window.defined(element.closest(selector)).getBoundingClientRect()
      const corners: [number, number][] = [
        [box.left + inset, box.top + inset],
        [box.right - inset, box.top + inset],
        [box.left + inset, box.bottom - inset],
        [box.right - inset, box.bottom - inset],
      ]
      // Tooltip 面板是 pointer-events: none，命中测试会穿过它；取点时临时放开，判的仍是绘制层叠。
      const pointerEvents = element.style.pointerEvents
      if (element.getAttribute('role') === 'tooltip') element.style.pointerEvents = 'auto'
      const inside = corners.every(([x, y]) => element.contains(document.elementFromPoint(x, y)))
      element.style.pointerEvents = pointerEvents
      return { overflows: side === 'top' ? box.top < outer.top : box.bottom > outer.bottom, inside }
    },
    [container, edge, INSET] as const,
  )
}

const WHOLE = { overflows: true, inside: true }

it('卡片页脚的菜单伸出卡片并完整显示', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Pickup actions' }).click()
    const menu = page.locator('.kxed-card .kxed-menu-panel[role=menu]')
    await menu.waitFor()
    expect(await wholeOutside(menu, '.kxed-card', 'bottom')).toStrictEqual(WHOLE)
  })
})

it('卡片外观 infolist 首行的 tooltip 在边框上方完整显示', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    const anchor = page.locator('.kxed-infolist[data-kxed-surface="card"] .kxed-infolist-entry-tooltip').first()
    await anchor.hover()
    const tooltip = anchor.locator(':scope > [role="tooltip"]')
    await tooltip.waitFor()
    expect(await wholeOutside(tooltip, '.kxed-infolist[data-kxed-surface="card"]', 'top')).toStrictEqual(WHOLE)
  })
})

// /detail 首个 entry 贴着页面起始边：居中的说明会越出视口左缘，Floating UI 的 shift 把它平移回视口内。
it('贴着页面起始边的条目上 tooltip 留在视口内', async () => {
  for (const width of [1440, 375]) {
    await within(await open(browser, '/detail', LIGHT), async (page) => {
      await page.setViewportSize({ width, height: 900 })
      const anchor = page.locator('.kxed-infolist-entry-tooltip').first()
      await anchor.hover()
      const tooltip = anchor.locator(':scope > [role="tooltip"]')
      await tooltip.waitFor()
      const box = await tooltip.evaluate(async (element) => {
        await Promise.allSettled(element.getAnimations().map((animation) => animation.finished))
        const { left, right } = element.getBoundingClientRect()
        return { left, right, viewport: document.documentElement.clientWidth }
      })
      expect(box.left >= 0 && box.right <= box.viewport, `${width}: tooltip 横跨 ${box.left}..${box.right}，视口宽 ${box.viewport}`).toBeTruthy()
    })
  }
})

it('滚动表格里的行菜单伸出滚动区并完整显示', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    // 表格贴近视口底部时菜单会翻到触发器上方，先把滚动区移到视口上部，菜单才会向下越过滚动区。
    await page
      .locator('.kxed-table-scroll')
      .first()
      .evaluate((element) => element.scrollIntoView({ block: 'start' }))
    await page.getByRole('button', { name: 'Shipment actions' }).nth(2).click()
    const menu = page.locator('.kxed-table-scroll .kxed-menu-panel[role=menu]').filter({ visible: true })
    await menu.waitFor()
    expect(await wholeOutside(menu, '.kxed-table-scroll', 'bottom')).toStrictEqual(WHOLE)
  })
})

// 固定格各自成层叠上下文，确认气泡从其中一格弹出，仍要整块盖在同列其他格之上。
it('从固定格打开的删除确认气泡完整盖在其他固定格之上', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    const table = page.locator('table', { has: page.locator('caption', { hasText: 'Warehouses' }) })
    const cellOf = (locator: Locator) => locator.locator('xpath=ancestor::td[1]')
    await table.locator('button.kxed-table-tree-toggle').first().click()
    await table.getByText('Dock A').waitFor()
    const toggle = table.locator('button.kxed-table-tree-toggle[aria-expanded="true"]')
    expect(await cellOf(toggle).getAttribute('class')).toMatch(/kxed-table-fixed-start/)

    const trigger = table.getByRole('button', { name: 'Delete warehouse' }).first()
    await trigger.click()
    const confirmation = page.getByRole('alertdialog').filter({ visible: true })
    await confirmation.waitFor()
    expect(await cellOf(trigger).getAttribute('class')).toMatch(/kxed-table-fixed-end/)
    expect(await inTopLayer(confirmation)).toBe(true)
    expect((await wholeOutside(confirmation, 'td', 'bottom')).inside).toBe(true)
    await expectAccessible(page)
  })
})

// 行内删除确认经 ActionSet 调用 `warehouses.delete`：点到确认这一步，服务端成功后发通知、面板收起。
it('确认删除仓库时调用对应过程并提示成功', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page, opened) => {
    const table = page.locator('table', { has: page.locator('caption', { hasText: 'Warehouses' }) })
    await table.getByRole('button', { name: 'Delete warehouse' }).first().click()
    const dialog = page.getByRole('alertdialog').filter({ visible: true })
    await dialog.waitFor()
    await dialog.getByRole('button', { name: 'Confirm' }).click()
    await sentMessage(opened, (body) => body.includes('"delete_warehouse"'))
    await page.locator('.kxed-notification', { hasText: 'Warehouse deleted' }).waitFor()
    await expect(dialog.waitFor({ state: 'hidden' })).resolves.not.toThrow()
  })
})

// 矮视口向上避让。增高到恰能向下展开且与吸底操作区相交时，四角仍须命中浮层。
it('抽屉底部的建议浮层滚动后可达，不被页脚盖住', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    const dialog = page.getByRole('dialog', { name: 'Edit shipment' })
    await dialog.waitFor()
    await page.waitForFunction(() => !document.querySelector('.kxed-drawer.kxed-drawer-enter'))
    await expectAccessible(page)
    const input = dialog.getByRole('combobox', { name: 'Carrier' })
    await input.focus()
    await input.press('ArrowDown')
    const popup = dialog.locator('.kxed-picker-popup')
    await popup.getByRole('option', { name: 'FedEx' }).waitFor()
    await popup.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
    await dialog.evaluate((panel) => panel.scrollTo({ top: panel.scrollHeight }))
    await dialog.locator('.kxed-picker-popup[data-kxed-placement="top"]').waitFor()
    expect((await wholeOutside(popup, '.kxed-drawer-body', 'bottom')).inside).toBe(true)
    const height = await dialog.evaluate((panel) => {
      const trigger = window.element('.kxed-autocomplete', panel).getBoundingClientRect()
      const footer = window.element('.kxed-drawer-footer', panel).offsetHeight
      return Math.ceil(trigger.bottom + panel.scrollTop + window.element('.kxed-picker-popup', panel).offsetHeight + footer / 2)
    })
    await page.setViewportSize({ width: LIGHT.viewport.width, height })
    await dialog.locator('.kxed-picker-popup[data-kxed-placement="bottom"]').waitFor()
    const seen = await wholeOutside(popup, '.kxed-drawer-body', 'bottom')
    expect(seen, '浮层伸出抽屉主体，四角命中的都是浮层自己').toStrictEqual(WHOLE)
  })
})

// /overlays 的 Dispatch 卡片：删除预设与表单对话框都不写标题，前者取缺省确认标题，后者取按钮文字；面板在 1440 与 375 宽下都留在视口里。
for (const viewport of [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]) {
  it(`${viewport.width}px 宽下没写标题的对话框取缺省确认标题或按钮文字`, async () => {
    await within(await open(browser, '/overlays', { ...LIGHT, viewport }), async (page, opened) => {
      const card = page.locator('.kxed-card', { has: page.getByRole('heading', { name: 'Dispatch', exact: true }) })
      for (const [trigger, heading, confirm, target] of [
        ['Delete', 'Delete this record?', 'Delete', 'delete'],
        ['Export shipments', 'Export shipments', 'Confirm', 'export_shipments'],
      ]) {
        await card.getByRole('button', { name: trigger, exact: true }).click()
        const dialog = page.getByRole('dialog', { name: heading, exact: true })
        await dialog.waitFor()
        const box = await dialog.evaluate(async (panel) => {
          await Promise.allSettled(panel.getAnimations().map((animation) => animation.finished))
          const { left, right } = panel.getBoundingClientRect()
          return { heading: window.element('.kxed-modal-heading', panel).textContent, left, right, viewport: document.documentElement.clientWidth }
        })
        expect(box.heading).toBe(heading)
        expect(box.left >= 0 && box.right <= box.viewport, JSON.stringify(box)).toBeTruthy()
        await dialog.getByRole('button', { name: confirm, exact: true }).click()
        await sentMessage(opened, (message) => message.includes(`"${target}"`))
        await dialog.waitFor({ state: 'hidden' })
      }
    })
  })
}

it('减少动态效果时弹窗不经离场阶段直接关闭', async () => {
  const opened = await open(browser, '/', LIGHT)
  await within(opened, async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    const dialog = page.getByRole('dialog', { name: 'Save profile' })
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await dialog.waitFor()
    await page.keyboard.press('Escape')
    await expect(dialog.waitFor({ state: 'hidden', timeout: 1_000 })).resolves.not.toThrow()
  })
})
