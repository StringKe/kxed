import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { MODES, axe, baseUrl, launch, open, sentMessage, within } from './support'

// widget-state 与 plan-state 两份服务端状态的字段合在一个类型里。
interface ServerState {
  notified: number
  shortcut: number
  countdown: number
  closed: string[]
  collapse: { panel: string; open: boolean }[]
  selected: string[]
  order: string[]
}

// /widgets 与 /plan 上由 runtime 的 Alpine CSP 组件与 data-livecell-* 委托属性驱动的交互；
// within 在每条用例末尾断言整页没有 pageerror、console error、livecell:error 与 CSP 违规。
const [LIGHT, DARK] = MODES
const INSTALL = 'cargo add kxed --features livecell-sdui'
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

function serverState(page: Page, id: string) {
  return page.evaluate((selector): ServerState => JSON.parse(window.defined(document.getElementById(selector)).textContent), id)
}

// 在测试进程里轮询服务端状态：字符串形式的 waitForFunction 要在页面里 eval，会被 script-src 'self' 拦下。
async function untilState(page: Page, id: string, check: (state: ServerState) => boolean, timeout = 5_000) {
  const deadline = Date.now() + timeout
  for (;;) {
    const state = await serverState(page, id)
    if (check(state)) return state
    if (Date.now() > deadline) throw new Error(`#${id} never matched: ${JSON.stringify(state)}`)
    await page.waitForTimeout(50)
  }
}

it('悬停时通知暂停计时，移开后经 $notifications.close 自行消失', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.locator('button[data-livecell-click="notify"]').click()
    const item = page.locator('.kxed-notification', { hasText: 'Draft saved' })
    await item.waitFor()
    const id = await item.getAttribute('data-notification-id')
    await item.hover()
    // 停留下限是 5 秒，悬停要超过它才能说明计时停了。
    await page.waitForTimeout(6_000)
    expect(await item.count(), '悬停中的通知计时器保持停止').toBe(1)
    await page.mouse.move(0, 400)
    await item.waitFor({ state: 'detached', timeout: 8_000 })
    await sentMessage(opened, (message) => message.includes('$notifications.close') && message.includes(defined(id, '通知 ID')))
    expect((await serverState(page, 'widget-state')).notified).toBe(1)
  })
})

// 已读通知靠次要文字色降级而不是透明度：标记已读后不透明度仍是 1。
for (const mode of [LIGHT, DARK]) {
  it(`${mode.name} 模式下已读通知靠文字变淡区分，不降不透明度`, async () => {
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
      expect(opacity).toBe('1')
      expect(await axe(page, '.kxed-notification[data-read="true"]')).toStrictEqual([])
    })
  })
}

it('Control 与 Meta 组合快捷键都能点中动作', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.keyboard.press('Control+e')
    await untilState(page, 'widget-state', (state) => state.shortcut === 1)
    await page.keyboard.press('Meta+e')
    await untilState(page, 'widget-state', (state) => state.shortcut === 2)
    await page.keyboard.press('e')
    await page.waitForTimeout(300)
    expect((await serverState(page, 'widget-state')).shortcut, '单独按键不匹配 mod+e').toBe(2)
    await sentMessage(opened, (message) => message.includes('"export"'))
  })
})

it('页签用方向键移动焦点，按 Enter 切换并写入 URL，按 Delete 关闭', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const tab = (index: number) => page.locator(`#workspace-tab-${index}`)
    const focused = () => page.evaluate(() => document.activeElement?.id)
    await tab(0).focus()
    await page.keyboard.press('ArrowRight')
    expect(await focused()).toBe('workspace-tab-1')
    expect(await tab(1).getAttribute('aria-selected'), '方向键只移动焦点').toBe('false')
    await page.keyboard.press('End')
    expect(await focused()).toBe('workspace-tab-2')
    await page.keyboard.press('ArrowRight')
    expect(await focused(), '焦点首尾循环').toBe('workspace-tab-0')
    await page.keyboard.press('ArrowRight')
    await page.keyboard.press('Enter')
    await page.waitForURL((url) => url.searchParams.get('workspace_tab') === 'activity')
    await page.waitForFunction(() => document.getElementById('workspace-tab-1')?.getAttribute('aria-selected') === 'true')
    expect(await page.locator('#workspace-panel-1').isVisible()).toBe(true)
    await tab(1).focus()
    await page.keyboard.press('Delete')
    await untilState(page, 'widget-state', (state) => state.closed.join() === 'activity')
    await page.waitForFunction(() => ![...document.querySelectorAll('[role=tab]')].some((tab) => tab.textContent === 'Activity'))
    await sentMessage(opened, (message) => message.includes('close_tab') && message.includes('activity'))
  })
})

it('Spoiler 能展开和收起被裁切的正文', async () => {
  // 文案断言英文，locale 不跟随本机语言。
  const opened = await open(browser, '/widgets', { ...LIGHT, locale: 'en' })
  await within(opened, async (page) => {
    const toggle = page.locator('.kxed-spoiler-toggle')
    const clipped = () => page.locator('.kxed-spoiler-body').evaluate((body) => body.classList.contains('kxed-spoiler-clipped'))
    await toggle.waitFor()
    expect(await toggle.getAttribute('aria-expanded')).toBe('false')
    expect(await toggle.textContent()).toBe('Show more')
    expect(await clipped()).toBe(true)
    await toggle.click()
    await page.waitForFunction(() => document.querySelector('.kxed-spoiler-toggle')?.getAttribute('aria-expanded') === 'true')
    expect(await toggle.textContent()).toBe('Show less')
    expect(await clipped()).toBe(false)
    await toggle.click()
    await page.waitForFunction(() => document.querySelector('.kxed-spoiler-toggle')?.textContent === 'Show more')
    expect(await clipped()).toBe(true)
  })
})

it('倒计时递减，归零时结束动作只发送一次', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const timer = page.locator('[role=timer]')
    const first = await timer.textContent()
    expect(first).not.toBe('00:00:00')
    await page.waitForFunction((start) => document.querySelector('[role=timer]')?.textContent !== start, first)
    await page.waitForFunction(() => document.querySelector('[role=timer]')?.textContent === '00:00:00', null, { timeout: 6_000 })
    await untilState(page, 'widget-state', (state) => state.countdown === 1)
    await page.waitForTimeout(1_500)
    expect((await serverState(page, 'widget-state')).countdown).toBe(1)
    await sentMessage(opened, (message) => message.includes('countdown_done'))
  })
})

it('全局搜索列出服务端结果，用键盘打开高亮项', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const input = page.getByRole('combobox', { name: 'Search pages' })
    await input.fill('us')
    await page.locator('[role=option]', { hasText: 'Users' }).waitFor()
    await sentMessage(opened, (message) => message.includes('field:$search.global.term'))
    await input.press('ArrowDown')
    expect(await page.locator('[role=option]').first().getAttribute('data-kxed-active')).toBe('true')
    await input.press('Escape')
    await page.locator('[role=listbox]').waitFor({ state: 'hidden' })
    expect(await input.inputValue(), 'Escape 关闭浮层但不清空搜索词').toBe('us')
    await input.blur()
    await input.focus()
    await page.locator('[role=listbox]').waitFor()
    await input.press('ArrowDown')
    await input.press('Enter')
    await page.waitForURL('**/users')
  })
})

it('live Collapse 把每次展开和收起发给服务端', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    const summary = page.locator('summary', { hasText: 'How is usage billed?' })
    await summary.click()
    await untilState(page, 'widget-state', (state) => state.collapse.length === 1 && state.collapse[0]?.panel === 'billing' && state.collapse[0].open === true)
    expect(await page.locator('details', { has: summary }).evaluate((details: HTMLDetailsElement) => details.open)).toBe(true)
    await summary.click()
    await untilState(page, 'widget-state', (state) => state.collapse.length === 2 && state.collapse[1]?.open === false)
    await sentMessage(opened, (message) => message.includes('field:$collapse.faq.billing'))
  })
})

it('复制键把代码块写进剪贴板', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: baseUrl() })
    await page.bringToFront()
    await page.locator('.kxed-code-block [data-livecell-copy]').click()
    await expect(page.waitForFunction((text) => navigator.clipboard.readText().then((value) => value === text), INSTALL)).resolves.not.toThrow()
  })
})

it('图片与头像加载失败时隐藏 img 并保留 fallback', async () => {
  const opened = await open(browser, '/widgets', LIGHT)
  await within(opened, async (page) => {
    await page.waitForFunction(() => {
      const images = [...document.querySelectorAll<HTMLImageElement>('img[data-livecell-hide-broken]')]
      return images.length === 2 && images.every((image) => image.style.display === 'none')
    })
    expect(await page.locator('[role=img][aria-label="Product photo"] [aria-hidden=true]').first().isVisible()).toBe(true)
    const avatar = page.locator('[role=img][aria-label="Ada Lovelace"]')
    expect((await avatar.textContent())?.trim()).toBe('AL')
    expect(await avatar.locator('[aria-hidden=true]').isVisible()).toBe(true)
  })
})

it('树形表格能展开子行，部分选中的父行标为不确定态', async () => {
  const opened = await open(browser, '/plan', LIGHT)
  await within(opened, async (page) => {
    const box = (key: string) => page.locator(`input.kxed-checkbox[value="${key}"]`)
    const toggle = page.locator('tr[data-livecell-key="row:api"] .kxed-table-tree-toggle')
    await toggle.click()
    await page.locator('tr[data-livecell-key="row:api-docs"]').waitFor()
    expect(await toggle.getAttribute('aria-expanded')).toBe('true')
    await box('api-docs').click()
    await untilState(page, 'plan-state', (state) => state.selected.join() === 'api-docs')
    await page.waitForFunction(() => document.querySelector<HTMLInputElement>('input.kxed-checkbox[value="api"]')?.indeterminate === true)
    expect(await box('api').isChecked()).toBe(false)
    await box('api-tests').click()
    await page.waitForFunction(() => {
      const parent = document.querySelector<HTMLInputElement>('input.kxed-checkbox[value="api"]')
      return parent?.checked === true && parent.indeterminate === false
    })
    await untilState(page, 'plan-state', (state) => state.selected.length === 3)
    await toggle.click()
    await page.locator('tr[data-livecell-key="row:api-docs"]').waitFor({ state: 'detached' })
  })
})

it('拖动清单行后服务端顺序随之调整', async () => {
  const opened = await open(browser, '/plan', LIGHT)
  await within(opened, async (page) => {
    const before = (await serverState(page, 'plan-state')).order
    const rows = () => page.evaluate(() => [...document.querySelectorAll<HTMLElement>('tr[data-livecell-reorder-key]')].map((row) => row.dataset.livecellReorderKey))
    expect(await rows()).toStrictEqual(before)
    const [first, third] = [defined(before[0], '首行'), defined(before[2], '第三行')]
    await page.dragAndDrop(`tr[data-livecell-reorder-key="${first}"]`, `tr[data-livecell-reorder-key="${third}"]`)
    const expected = [before[1], before[2], first, ...before.slice(3)]
    await untilState(page, 'plan-state', (state) => state.order.join() === expected.join())
    await page.waitForFunction((order) => JSON.stringify([...document.querySelectorAll<HTMLElement>('tr[data-livecell-reorder-key]')].map((row) => row.dataset.livecellReorderKey)) === order, JSON.stringify(expected))
    await sentMessage(opened, (message) => message.includes('$table.checklist.$reorder') && message.includes(`[0,2,"${first}"]`))
  })
})

it('单行提示条有没有关闭按钮都等高，图标与标题居中对齐', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    const alert = (title: string) => page.locator('.kxed-alert', { hasText: title })
    const geometry = (title: string) =>
      alert(title).evaluate((root) => {
        const center = (element: Element) => {
          const box = element.getBoundingClientRect()
          return box.top + box.height / 2
        }
        return { height: root.getBoundingClientRect().height, offset: Math.abs(center(window.element('.kxed-alert-icon', root)) - center(window.element('.kxed-alert-title', root))) }
      })
    await alert('Closable alert').locator('.kxed-alert-close').waitFor()
    const plain = await geometry('Plain alert')
    const closable = await geometry('Closable alert')
    expect(Math.abs(plain.height - closable.height) < 0.5, `两条提示条高度不同: ${plain.height} vs ${closable.height}`).toBeTruthy()
    expect(plain.offset <= 1 && closable.offset <= 1, `图标偏离标题中线: ${plain.offset}, ${closable.offset}`).toBeTruthy()
  })
})
