import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// / 页上的 Modal（Save profile）与 ActionGroup 渲染出的 Menu（Record actions）：开合走 x-transition 的阶段 class，
// 层级只取 --kxed-z-* token；within 在每条用例末尾断言整页没有脚本错误与 CSP 违规。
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
