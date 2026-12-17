import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, axe, baseUrl, launch, open, sentMessage, within } from './support.mjs'

// /widgets 与 /plan 上由 runtime 的 Alpine CSP 组件与 data-livecell-* 委托属性驱动的交互；
// within 在每条用例末尾断言整页没有 pageerror、console error、livecell:error 与 CSP 违规。
const [LIGHT, DARK] = MODES
const INSTALL = 'cargo add kxed --features livecell-sdui'
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

function serverState(page, id) {
  return page.evaluate((selector) => JSON.parse(document.getElementById(selector).textContent), id)
}

// 在测试进程里轮询服务端状态：字符串形式的 waitForFunction 要在页面里 eval，会被 script-src 'self' 拦下。
async function untilState(page, id, check, timeout = 5_000) {
  const deadline = Date.now() + timeout
  for (;;) {
    const state = await serverState(page, id)
    if (check(state)) return state
    if (Date.now() > deadline) throw new Error(`#${id} never matched: ${JSON.stringify(state)}`)
    await page.waitForTimeout(50)
  }
}

test('notification pauses while hovered and dismisses itself through $notifications.close', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.locator('button[data-livecell-click="notify"]').click()
    const item = page.locator('.kxed-notification', { hasText: 'Draft saved' })
    await item.waitFor()
    const id = await item.getAttribute('data-notification-id')
    await item.hover()
    await page.waitForTimeout(2_000)
    assert.equal(await item.count(), 1, 'a hovered notification keeps its timer stopped')
    await page.mouse.move(0, 400)
    await item.waitFor({ state: 'detached', timeout: 4_000 })
    await sentMessage(opened, (message) => message.includes('$notifications.close') && message.includes(id))
    assert.equal((await serverState(page, 'widget-state')).notified, 1)
  })
})

// 已读通知靠次要文字色降级而不是透明度：标记已读后不透明度仍是 1。
for (const mode of [LIGHT, DARK]) {
  test(`a read notification dims its text instead of its opacity in ${mode.name}`, async () => {
    await within(await open(browser, '/widgets', mode), async (page) => {
      await page.locator('button[data-livecell-click="notify"]').click()
      const item = page.locator('.kxed-notification', { hasText: 'Draft saved' })
      await item.waitFor()
      await item.hover()
      const opacity = await item.evaluate(async (element) => {
        element.setAttribute('data-read', 'true')
        await Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished))
        return getComputedStyle(element).opacity
      })
      assert.equal(opacity, '1')
      assert.deepEqual(await axe(page, '.kxed-notification[data-read="true"]'), [])
    })
  })
}

test('keyboard shortcut clicks the action with Control and Meta', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.keyboard.press('Control+e')
    await untilState(page, 'widget-state', (state) => state.shortcut === 1)
    await page.keyboard.press('Meta+e')
    await untilState(page, 'widget-state', (state) => state.shortcut === 2)
    await page.keyboard.press('e')
    await page.waitForTimeout(300)
    assert.equal((await serverState(page, 'widget-state')).shortcut, 2, 'a bare key does not match mod+e')
    await sentMessage(opened, (message) => message.includes('"export"'))
  })
})

test('tabs move focus with arrows, switch on Enter into the URL and close on Delete', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const tab = (index) => page.locator(`#workspace-tab-${index}`)
    const focused = () => page.evaluate(() => document.activeElement?.id)
    await tab(0).focus()
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(), 'workspace-tab-1')
    assert.equal(await tab(1).getAttribute('aria-selected'), 'false', 'arrow keys only move focus')
    await page.keyboard.press('End')
    assert.equal(await focused(), 'workspace-tab-2')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(), 'workspace-tab-0', 'focus wraps around')
    await page.keyboard.press('ArrowRight')
    await page.keyboard.press('Enter')
    await page.waitForURL((url) => url.searchParams.get('workspace_tab') === 'activity')
    await page.waitForFunction(() => document.getElementById('workspace-tab-1')?.getAttribute('aria-selected') === 'true')
    assert.equal(await page.locator('#workspace-panel-1').isVisible(), true)
    await tab(1).focus()
    await page.keyboard.press('Delete')
    await untilState(page, 'widget-state', (state) => state.closed.join() === 'activity')
    await page.waitForFunction(() => ![...document.querySelectorAll('[role=tab]')].some((tab) => tab.textContent === 'Activity'))
    await sentMessage(opened, (message) => message.includes('close_tab') && message.includes('activity'))
  })
})

test('spoiler expands and collapses the clipped body', async () => {
  // 文案断言英文，locale 不跟随本机语言。
  const opened = await open(browser, '/widgets', { ...LIGHT, locale: 'en' })
  await within(opened, async (page) => {
    const toggle = page.locator('.kxed-spoiler-toggle')
    const clipped = () => page.locator('.kxed-spoiler-body').evaluate((body) => body.classList.contains('kxed-spoiler-clipped'))
    await toggle.waitFor()
    assert.equal(await toggle.getAttribute('aria-expanded'), 'false')
    assert.equal(await toggle.textContent(), 'Show more')
    assert.equal(await clipped(), true)
    await toggle.click()
    await page.waitForFunction(() => document.querySelector('.kxed-spoiler-toggle')?.getAttribute('aria-expanded') === 'true')
    assert.equal(await toggle.textContent(), 'Show less')
    assert.equal(await clipped(), false)
    await toggle.click()
    await page.waitForFunction(() => document.querySelector('.kxed-spoiler-toggle')?.textContent === 'Show more')
    assert.equal(await clipped(), true)
  })
})

test('countdown ticks down and sends its finish action exactly once', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const timer = page.locator('[role=timer]')
    const first = await timer.textContent()
    assert.notEqual(first, '00:00:00')
    await page.waitForFunction((start) => document.querySelector('[role=timer]')?.textContent !== start, first)
    await page.waitForFunction(() => document.querySelector('[role=timer]')?.textContent === '00:00:00', null, { timeout: 6_000 })
    await untilState(page, 'widget-state', (state) => state.countdown === 1)
    await page.waitForTimeout(1_500)
    assert.equal((await serverState(page, 'widget-state')).countdown, 1)
    await sentMessage(opened, (message) => message.includes('countdown_done'))
  })
})

test('global search lists server results and opens the highlighted one with the keyboard', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const input = page.getByRole('combobox', { name: 'Search pages' })
    await input.fill('us')
    await page.locator('[role=option]', { hasText: 'Users' }).waitFor()
    await sentMessage(opened, (message) => message.includes('field:$search.global.term'))
    await input.press('ArrowDown')
    assert.equal(await page.locator('[role=option]').first().getAttribute('data-kxed-active'), 'true')
    await input.press('Escape')
    await page.locator('[role=listbox]').waitFor({ state: 'hidden' })
    assert.equal(await input.inputValue(), 'us', 'Escape closes the open panel without clearing the term')
    await input.blur()
    await input.focus()
    await page.locator('[role=listbox]').waitFor()
    await input.press('ArrowDown')
    await input.press('Enter')
    await page.waitForURL('**/users')
  })
})

test('live collapse sends every open and close to the server', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const summary = page.locator('summary', { hasText: 'How is usage billed?' })
    await summary.click()
    await untilState(page, 'widget-state', (state) => state.collapse.length === 1 && state.collapse[0].panel === 'billing' && state.collapse[0].open === true)
    assert.equal(await page.locator('details', { has: summary }).evaluate((details) => details.open), true)
    await summary.click()
    await untilState(page, 'widget-state', (state) => state.collapse.length === 2 && state.collapse[1].open === false)
    await sentMessage(opened, (message) => message.includes('field:$collapse.faq.billing'))
  })
})

test('copy button writes the code block to the clipboard', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: baseUrl() })
    await page.bringToFront()
    await page.locator('.kxed-code-block [data-livecell-copy]').click()
    await page.waitForFunction((text) => navigator.clipboard.readText().then((value) => value === text), INSTALL)
  })
})

test('broken image and avatar hide the img and keep their fallback', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.waitForFunction(() => {
      const images = [...document.querySelectorAll('img[data-livecell-hide-broken]')]
      return images.length === 2 && images.every((image) => image.style.display === 'none')
    })
    assert.equal(await page.locator('[role=img][aria-label="Product photo"] [aria-hidden=true]').first().isVisible(), true)
    const avatar = page.locator('[role=img][aria-label="Ada Lovelace"]')
    assert.equal((await avatar.textContent()).trim(), 'AL')
    assert.equal(await avatar.locator('[aria-hidden=true]').isVisible(), true)
  })
})

test('tree table expands children and marks a partly selected parent indeterminate', async () => {
  const opened = await open(browser, '/plan', LIGHT)
  await within(opened, async (page) => {
    const box = (key) => page.locator(`input.kxed-checkbox[value="${key}"]`)
    const toggle = page.locator('tr[data-livecell-key="row:api"] .kxed-table-tree-toggle')
    await toggle.click()
    await page.locator('tr[data-livecell-key="row:api-docs"]').waitFor()
    assert.equal(await toggle.getAttribute('aria-expanded'), 'true')
    await box('api-docs').click()
    await untilState(page, 'plan-state', (state) => state.selected.join() === 'api-docs')
    await page.waitForFunction(() => document.querySelector('input.kxed-checkbox[value="api"]')?.indeterminate === true)
    assert.equal(await box('api').isChecked(), false)
    await box('api-tests').click()
    await page.waitForFunction(() => {
      const parent = document.querySelector('input.kxed-checkbox[value="api"]')
      return parent?.checked === true && parent.indeterminate === false
    })
    await untilState(page, 'plan-state', (state) => state.selected.length === 3)
    await toggle.click()
    await page.locator('tr[data-livecell-key="row:api-docs"]').waitFor({ state: 'detached' })
  })
})

test('dragging a checklist row reorders it on the server', async () => {
  const opened = await open(browser, '/plan', LIGHT)
  await within(opened, async (page) => {
    const before = (await serverState(page, 'plan-state')).order
    const rows = () => page.evaluate(() => [...document.querySelectorAll('tr[data-livecell-reorder-key]')].map((row) => row.dataset.livecellReorderKey))
    assert.deepEqual(await rows(), before)
    const [first, , third] = before
    await page.dragAndDrop(`tr[data-livecell-reorder-key="${first}"]`, `tr[data-livecell-reorder-key="${third}"]`)
    const expected = [before[1], before[2], first, ...before.slice(3)]
    await untilState(page, 'plan-state', (state) => state.order.join() === expected.join())
    await page.waitForFunction((order) => JSON.stringify([...document.querySelectorAll('tr[data-livecell-reorder-key]')].map((row) => row.dataset.livecellReorderKey)) === order, JSON.stringify(expected))
    await sentMessage(opened, (message) => message.includes('$table.checklist.$reorder') && message.includes(`[0,2,"${first}"]`))
  })
})

test('single-line alerts keep one height with or without a close button and center the icon on the title', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    const alert = (title) => page.locator('.kxed-alert', { hasText: title })
    const geometry = (title) =>
      alert(title).evaluate((root) => {
        const center = (element) => {
          const box = element.getBoundingClientRect()
          return box.top + box.height / 2
        }
        return { height: root.getBoundingClientRect().height, offset: Math.abs(center(root.querySelector('.kxed-alert-icon')) - center(root.querySelector('.kxed-alert-title'))) }
      })
    await alert('Closable alert').locator('.kxed-alert-close').waitFor()
    const plain = await geometry('Plain alert')
    const closable = await geometry('Closable alert')
    assert.ok(Math.abs(plain.height - closable.height) < 0.5, `alert heights differ: ${plain.height} vs ${closable.height}`)
    assert.ok(plain.offset <= 1 && closable.offset <= 1, `icon is off the title center: ${plain.offset}, ${closable.offset}`)
  })
})
