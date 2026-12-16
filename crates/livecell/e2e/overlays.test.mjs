import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, sentMessage, within } from './support.mjs'

// / 页上的 Modal（Save profile）与 ActionGroup 渲染出的 Menu（Record actions）：开合走 x-transition 的阶段 class，层级只取 --kxed-z-* token；within 在每条用例末尾断言整页没有脚本错误与 CSP 违规。
const [LIGHT] = MODES
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

const zToken = (page, name) => page.evaluate((token) => getComputedStyle(document.documentElement).getPropertyValue(token).trim(), name)
const zIndex = (locator) => locator.evaluate((element) => getComputedStyle(element).zIndex)

// 关闭与读数在同一个 evaluate 里：Escape 之后 x-show 在 microtask 里挂上离开 class，一个 task 之后过渡还没结束。
function escapeMidway(page, selector, leaveClass) {
  return page.evaluate(
    async ([target, name]) => {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      await new Promise((resolve) => setTimeout(resolve, 0))
      const element = document.querySelector(target)
      return { leaving: element.classList.contains(name), visible: element.getClientRects().length > 0 }
    },
    [selector, leaveClass],
  )
}

test('modal opens above the page and closes through its leave stage', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const dialog = page.getByRole('dialog', { name: 'Save profile' })
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await dialog.waitFor()
    const root = '.kxed-modal:has(> [aria-labelledby="kxed-modal-save-heading"])'
    assert.equal(await zIndex(page.locator(root)), await zToken(page, '--kxed-z-overlay'))
    assert.deepEqual(await escapeMidway(page, root, 'kxed-modal-leave'), { leaving: true, visible: true })
    await dialog.waitFor({ state: 'hidden' })
  })
})

test('a modal on a 375px viewport fits inside it', async () => {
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
    assert.ok(box.left >= 0 && box.right <= box.viewport, `the modal spans ${box.left}..${box.right} in ${box.viewport}`)
  })
})

test('action group menu opens above the page, keeps a confirming modal on top and closes through slide', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const trigger = page.getByRole('button', { name: 'Record actions' })
    const menu = page.locator('[role=menu][aria-labelledby]', { has: page.getByRole('menuitem') }).first()
    await trigger.click()
    await menu.waitFor()
    assert.equal(await zIndex(menu), await zToken(page, '--kxed-z-dropdown'))
    const rows = await page.getByRole('menuitem').evaluateAll((items) => items.filter((item) => item.getClientRects().length > 0).map((item) => item.offsetHeight))
    assert.ok(rows.length > 0 && rows.every((height) => height === rows[0]), `menu rows share one height: ${rows}`)
    assert.deepEqual(await escapeMidway(page, '.kxed-menu-panel[role=menu]', 'kxed-motion-slide-leave'), { leaving: true, visible: true })
    await menu.waitFor({ state: 'hidden' })

    await trigger.click()
    await page.getByRole('menuitem', { name: 'Edit' }).click()
    const dialog = page.getByRole('dialog', { name: 'Edit profile' })
    await dialog.waitFor()
    const hit = await dialog.evaluate((element) => {
      const box = element.getBoundingClientRect()
      return element.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2))
    })
    assert.equal(hit, true, 'the modal opened from a menu item is not covered or clipped by the menu')
  })
})

// calc 里类型不合的声明会在计算值阶段整条失效，内边距退回 0；这里用 token 解析出的像素值核对实际几何。
const tokenLengths = (page, names) =>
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

test('menu items and group headings keep the padding derived from their tokens', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Page links' }).click()
    const panel = page.locator('.kxed-menu-panel', { has: page.locator('.kxed-menu-heading') })
    await panel.waitFor()
    const [space, dense, boxSm, boxXs] = await tokenLengths(page, ['--kxed-space-3', '--kxed-row-height-dense', '--kxed-line-box-sm', '--kxed-line-box-xs'])
    const paddings = (selector) =>
      panel
        .locator(selector)
        .first()
        .evaluate((element) => {
          const style = getComputedStyle(element)
          return [style.paddingInlineStart, style.paddingBlockStart, style.paddingBlockEnd].map(parseFloat)
        })
    const near = (actual, expected, label) => assert.ok(Math.abs(actual - expected) < 0.5, `${label}: ${actual} vs ${expected}`)
    const [itemStart, itemTop, itemBottom] = await paddings('.kxed-menu-item')
    near(itemStart, space, 'menu item padding-inline-start')
    near(itemTop, (dense - boxSm) / 2, 'menu item padding-block-start')
    near(itemBottom, (dense - boxSm) / 2, 'menu item padding-block-end')
    const [headingStart, headingTop, headingBottom] = await paddings('.kxed-menu-heading')
    near(headingStart, space, 'menu heading padding-inline-start')
    near(headingTop, (dense - boxXs) / 2, 'menu heading padding-block-start')
    near(headingBottom, (dense - boxXs) / 2, 'menu heading padding-block-end')
  })
})

// 禁用的 Link 菜单项没有 href：点击不导航，方向键漫游跳过它，外观取禁用色与 not-allowed 光标。
test('a disabled link item is skipped by arrow keys and does not navigate', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Page links' }).click()
    const users = page.getByRole('menuitem', { name: 'Users' })
    const archive = page.getByRole('menuitem', { name: 'Archive' })
    await archive.waitFor()
    assert.equal(await archive.getAttribute('href'), null)
    assert.equal(await archive.getAttribute('aria-disabled'), 'true')
    assert.equal(await archive.evaluate((element) => getComputedStyle(element).cursor), 'not-allowed')
    await users.focus()
    await page.keyboard.press('ArrowDown')
    assert.equal(await page.evaluate(() => document.activeElement?.textContent?.trim()), 'Users')
    const before = page.url()
    await archive.click({ force: true })
    assert.equal(page.url(), before)
  })
})

// 建议浮层比 Modal 面板的剩余高度长：面板裁切时下沿两角落在遮罩上，而不是浮层里。
test('a suggestion popup at the bottom of a modal shows whole', async () => {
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
    assert.deepEqual(await wholeOutside(popup, '.kxed-modal-panel', 'bottom'), WHOLE, 'the popup reaches past the panel edge and every corner is the popup itself')
  })
})

// /overlays 页：浮层伸出所在容器的哪条边由 edge 指定，四角离边 INSET 取点，命中的必须是浮层自己。
// 浮层圆角 8px，角上的点距圆心 (8 - INSET) × √2，须小于 8 才落在圆弧内，所以 INSET 至少 3；圆角再变时按此重算。
const INSET = 3
function wholeOutside(locator, container, edge) {
  return locator.evaluate(
    async (element, [selector, side, inset]) => {
      await Promise.allSettled(element.getAnimations().map((animation) => animation.finished))
      await new Promise((resolve) => requestAnimationFrame(resolve))
      const box = element.getBoundingClientRect()
      const outer = element.closest(selector).getBoundingClientRect()
      const corners = [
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
    [container, edge, INSET],
  )
}

const WHOLE = { overflows: true, inside: true }

test('a card footer menu reaches past the card and shows whole', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Pickup actions' }).click()
    const menu = page.locator('.kxed-card .kxed-menu-panel[role=menu]')
    await menu.waitFor()
    assert.deepEqual(await wholeOutside(menu, '.kxed-card', 'bottom'), WHOLE)
  })
})

test('a tooltip on the first row of a card-surface infolist shows whole above the frame', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    const anchor = page.locator('.kxed-infolist[data-kxed-surface="card"] .kxed-infolist-entry-tooltip').first()
    await anchor.hover()
    const tooltip = anchor.locator(':scope > [role="tooltip"]')
    await tooltip.waitFor()
    assert.deepEqual(await wholeOutside(tooltip, '.kxed-infolist[data-kxed-surface="card"]', 'top'), WHOLE)
  })
})

// /detail 首个 entry 贴着页面起始边：居中的说明会越出视口左缘，anchor positioning 的回退让它贴着值的起始端铺开。
test('a tooltip on an entry at the page start edge stays inside the viewport', async () => {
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
      assert.ok(box.left >= 0 && box.right <= box.viewport, `${width}: tooltip spans ${box.left}..${box.right} in ${box.viewport}`)
    })
  }
})

test('a row menu in a scrolling table reaches past the scroll area and shows whole', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    // 表格贴近视口底部时菜单会翻到触发器上方，先把滚动区移到视口上部，菜单才会向下越过滚动区。
    await page
      .locator('.kxed-table-scroll')
      .first()
      .evaluate((element) => element.scrollIntoView({ block: 'start' }))
    await page.getByRole('button', { name: 'Shipment actions' }).nth(2).click()
    const menu = page.locator('.kxed-table-scroll .kxed-menu-panel[role=menu]').filter({ visible: true })
    await menu.waitFor()
    assert.deepEqual(await wholeOutside(menu, '.kxed-table-scroll', 'bottom'), WHOLE)
  })
})

// 展开的树节点留在 sticky 层，确认浮层使用 dropdown 层，所在固定格须高于同列其他格且低于顶栏。
test('an expanded tree node stays sticky, the delete confirmation lifts its cell below the topbar and uses the dropdown layer', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    const table = page.locator('table', { has: page.locator('caption', { hasText: 'Warehouses' }) })
    const cellOf = (locator) => locator.locator('xpath=ancestor::td[1]')
    await table.locator('button.kxed-table-tree-toggle').first().click()
    await table.getByText('Dock A').waitFor()
    const toggle = table.locator('button.kxed-table-tree-toggle[aria-expanded="true"]')
    assert.match(await cellOf(toggle).getAttribute('class'), /kxed-table-fixed-start/)
    assert.equal(await zIndex(cellOf(toggle)), await zToken(page, '--kxed-z-sticky'))

    const trigger = table.getByRole('button', { name: 'Delete warehouse' }).first()
    await trigger.click()
    const confirmation = page.getByRole('alertdialog').filter({ visible: true })
    await confirmation.waitFor()
    assert.match(await cellOf(trigger).getAttribute('class'), /kxed-table-fixed-end/)
    assert.equal(await zIndex(confirmation), await zToken(page, '--kxed-z-dropdown'))
    const lifted = Number(await zIndex(cellOf(trigger)))
    assert.equal(lifted, Number(await zToken(page, '--kxed-z-topbar')) - 1)
    assert.ok(lifted > Number(await zToken(page, '--kxed-z-sticky')))
    assert.equal(await zIndex(cellOf(toggle)), await zToken(page, '--kxed-z-sticky'))
  })
})

// 行内删除确认经 ActionSet 调用 `warehouses.delete`：点到确认这一步，服务端成功后发通知、面板收起。
test('confirming a warehouse delete calls its procedure and reports success', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page, opened) => {
    const table = page.locator('table', { has: page.locator('caption', { hasText: 'Warehouses' }) })
    await table.getByRole('button', { name: 'Delete warehouse' }).first().click()
    const dialog = page.getByRole('alertdialog').filter({ visible: true })
    await dialog.waitFor()
    await dialog.getByRole('button', { name: 'Confirm' }).click()
    await sentMessage(opened, (body) => body.includes('"delete_warehouse"'))
    await page.locator('.kxed-notification', { hasText: 'Warehouse deleted' }).waitFor()
    await dialog.waitFor({ state: 'hidden' })
  })
})

// 矮视口向上避让。增高到恰能向下展开且与吸底操作区相交时，四角仍须命中浮层。
test('a suggestion popup at the bottom of a drawer is reachable by scrolling and not covered by the footer', async () => {
  await within(await open(browser, '/overlays', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Edit shipment' }).click()
    const dialog = page.getByRole('dialog', { name: 'Edit shipment' })
    await dialog.waitFor()
    await page.waitForFunction(() => !document.querySelector('.kxed-drawer.kxed-drawer-enter'))
    const input = dialog.getByRole('combobox', { name: 'Carrier' })
    await input.focus()
    await input.press('ArrowDown')
    const popup = dialog.locator('.kxed-picker-popup')
    await popup.getByRole('option', { name: 'FedEx' }).waitFor()
    await popup.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
    await dialog.evaluate((panel) => panel.scrollTo({ top: panel.scrollHeight }))
    await dialog.locator('.kxed-picker-popup[data-kxed-placement="top"]').waitFor()
    assert.equal((await wholeOutside(popup, '.kxed-drawer-body', 'bottom')).inside, true)
    const height = await dialog.evaluate((panel) => {
      const trigger = panel.querySelector('.kxed-autocomplete').getBoundingClientRect()
      const footer = panel.querySelector('.kxed-drawer-footer').offsetHeight
      return Math.ceil(trigger.bottom + panel.scrollTop + panel.querySelector('.kxed-picker-popup').offsetHeight + footer / 2)
    })
    await page.setViewportSize({ width: LIGHT.viewport.width, height })
    await dialog.locator('.kxed-picker-popup[data-kxed-placement="bottom"]').waitFor()
    const seen = await wholeOutside(popup, '.kxed-drawer-body', 'bottom')
    assert.deepEqual(seen, WHOLE, 'the popup reaches past the drawer body and every corner is the popup itself')
  })
})

// /overlays 的 Dispatch 卡片：删除预设与表单对话框都不写标题，前者取缺省确认标题，后者取按钮文字；面板在 1440 与 375 宽下都留在视口里。
for (const viewport of [
  { width: 1440, height: 900 },
  { width: 375, height: 812 },
]) {
  test(`untitled dialogs at ${viewport.width}px take the default heading and the button text`, async () => {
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
          return { heading: panel.querySelector('.kxed-modal-heading').textContent, left, right, viewport: document.documentElement.clientWidth }
        })
        assert.equal(box.heading, heading)
        assert.ok(box.left >= 0 && box.right <= box.viewport, JSON.stringify(box))
        await dialog.getByRole('button', { name: confirm, exact: true }).click()
        await sentMessage(opened, (message) => message.includes(`"${target}"`))
        await dialog.waitFor({ state: 'hidden' })
      }
    })
  })
}

test('with reduced motion the modal closes without a leave stage', async () => {
  const opened = await open(browser, '/', LIGHT)
  await within(opened, async (page) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    const dialog = page.getByRole('dialog', { name: 'Save profile' })
    await page.getByRole('button', { name: 'Save', exact: true }).click()
    await dialog.waitFor()
    await page.keyboard.press('Escape')
    await dialog.waitFor({ state: 'hidden', timeout: 1_000 })
  })
})
