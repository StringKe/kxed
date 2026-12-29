import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { MODES, launch, open, within, type Mode } from './support'

// /notes 是 Fly Panel 下的 Resource：桌面折叠侧栏、悬停说明的方向，以及经面包屑回列表后的滚动位置。
const [LIGHT] = MODES
const SHORT: Mode = { name: 'short', colorScheme: 'light', viewport: { width: 1280, height: 320 } }
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 侧栏宽度带过渡：收窄途中悬停，鼠标落点随后落在条目之外，名称说明不会打开，所以等过渡结束再交给用例。
async function collapseSidebar(page: Page) {
  await page.locator('.kxed-panel-sidebar-collapse button').click()
  await page.waitForFunction(() => document.querySelector('.kxed-panel')?.getAttribute('data-kxed-sidebar') === 'collapsed')
  await page.locator('.kxed-panel').evaluate(async (element) => {
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    await Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished))
  })
}

// 桌面折叠后侧栏只剩图标列：每一项仍有可见的图标或首字、按名称可找到，悬停给出带名称的 SDUI Tooltip。
it('桌面侧栏折叠后每一项仍可见、有名称，悬停时给出说明', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    await collapseSidebar(page)
    const entries = await page.evaluate(() =>
      [...document.querySelectorAll('.kxed-panel-sidebar .kxed-navigation .kxed-nav-item')].map((item) => {
        const mark = item.querySelector('.kxed-nav-item-icon, .kxed-nav-initial')
        const box = mark?.getBoundingClientRect()
        return { label: item.querySelector('.kxed-nav-item-label')?.textContent?.trim() ?? '', mark: !!box && box.width > 0 && box.height > 0 }
      }),
    )
    expect(entries.length > 0, '侧栏至少列出一项').toBeTruthy()
    expect(
      entries.filter(({ label, mark }) => !label || !mark),
      '折叠后缺少可见标记或名称的条目',
    ).toStrictEqual([])
    const navItems = page.locator('.kxed-panel-sidebar .kxed-nav-item')
    for (const { label } of entries) await page.getByRole('link', { name: label, exact: true }).and(navItems).first().waitFor()
    const first = page.locator('.kxed-panel-sidebar .kxed-nav-tooltip').first()
    await first.locator('.kxed-nav-item').hover()
    const tip = first.locator(':scope > [role="tooltip"]')
    await tip.waitFor()
    expect((await tip.textContent())?.trim()).toBe(entries[0]?.label)
    // end 方向的缩放原点贴着触发器一侧：从左到右在面板左缘，从右到左在面板右缘。
    const origin = () => tip.evaluate((panel: HTMLElement) => ({ x: parseFloat(getComputedStyle(panel).transformOrigin), width: panel.offsetWidth, direction: getComputedStyle(panel).direction }))
    const ltr = await origin()
    expect(ltr.direction).toBe('ltr')
    expect(ltr.x).toBe(0)
    await page.mouse.move(LIGHT.viewport.width / 2, 0)
    await tip.waitFor({ state: 'hidden' })
    await page.evaluate(() => (document.documentElement.dir = 'rtl'))
    await first.locator('.kxed-nav-item').hover()
    await tip.waitFor()
    const rtl = await origin()
    expect(rtl.direction).toBe('rtl')
    expect(Math.abs(rtl.x - rtl.width) < 1, JSON.stringify(rtl)).toBeTruthy()
  })
})

// /panel 的「Order detail」与「Overlays」同首字：折叠后徽记互不相同；Notes 的计数收成条目右上角的圆点，名称说明带计数。
it('折叠侧栏能区分首字相同的条目，徽章收成角上的圆点', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await collapseSidebar(page)
    const marks = await page.evaluate(() => [...document.querySelectorAll('.kxed-panel-sidebar .kxed-nav-item .kxed-nav-initial')].map((mark) => mark.textContent))
    expect(marks.includes('Or') && marks.includes('Ov'), JSON.stringify(marks)).toBeTruthy()
    expect(new Set(marks).size, `折叠后的标记重复 ${JSON.stringify(marks)}`).toBe(marks.length)
    const dot = await page.evaluate(() => {
      const badge = window.element('.kxed-panel-sidebar .kxed-nav-badge')
      const item = window.defined(badge.closest('.kxed-nav-item')).getBoundingClientRect()
      const box = badge.getBoundingClientRect()
      return { visible: box.width > 0 && box.height > 0, inside: box.left >= item.left && box.right <= item.right && box.top >= item.top && box.bottom <= item.bottom, endHalf: box.left > (item.left + item.right) / 2, topHalf: box.bottom < (item.top + item.bottom) / 2 + box.height, text: badge.textContent }
    })
    expect(dot).toStrictEqual({ visible: true, inside: true, endHalf: true, topHalf: true, text: '3' })
    const notes = page.locator('.kxed-panel-sidebar .kxed-nav-tooltip').filter({ has: page.locator('.kxed-nav-badge', { hasText: '3' }) })
    await notes.locator('.kxed-nav-item').hover()
    const tip = notes.locator(':scope > [role="tooltip"]')
    await tip.waitFor()
    expect((await tip.textContent())?.trim()).toBe('Notes (3)')
  })
})

// /panel 的 Users 是延迟徽章：首屏只有空壳，推送端 morph 之后徽章与折叠侧栏的名称说明都带上计数。
it('延迟徽章推送到达后，徽章与折叠名称说明都带上计数', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const users = page.locator('.kxed-panel-sidebar .kxed-nav-tooltip').filter({ has: page.locator('a[href="/users"]') })
    expect((await users.locator('.kxed-nav-badge').textContent())?.trim()).toBe('')
    await page.getByRole('button', { name: 'Load user count', exact: true }).click()
    await page.waitForFunction(() => document.querySelector('.kxed-panel-sidebar a[href="/users"]')?.closest('.kxed-nav-tooltip')?.querySelector('.kxed-nav-badge')?.textContent.trim() === '23')
    await collapseSidebar(page)
    await users.locator('.kxed-nav-item').hover()
    const tip = users.locator(':scope > [role="tooltip"]')
    await tip.waitFor()
    expect((await tip.textContent())?.trim()).toBe('Users (23)')
  })
})

// 从列表进入子页再经面包屑回到列表，页面回到离开时的滚动位置，不停在页顶。
it('经面包屑回到列表时恢复离开时的滚动位置', async () => {
  await within(await open(browser, '/notes', SHORT), async (page) => {
    const left = await page.evaluate(() => {
      window.scrollTo(0, document.documentElement.scrollHeight)
      return window.scrollY
    })
    expect(left > 0, '列表高于视口').toBeTruthy()
    // 点滚到底后仍在视口里的末行：点首行时 Playwright 会先把它滚进视口，离开时记下的就不是这个位置。
    await page.locator('.kxed-table a[data-livecell-navigate][href^="/notes/"]').last().click()
    await page.waitForURL((url) => url.pathname !== '/notes')
    await page.locator('.kxed-breadcrumb-link[href="/notes"]').click()
    await page.waitForURL((url) => url.pathname === '/notes')
    await page.waitForFunction((expected) => Math.abs(window.scrollY - expected) <= 1, left)
  })
})
