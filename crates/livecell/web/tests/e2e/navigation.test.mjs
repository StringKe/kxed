import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { MODES, launch, open, within } from './support.mjs'

// /notes 是 Fly Panel 下的 Resource：桌面折叠侧栏、悬停说明的方向，以及经面包屑回列表后的滚动位置。
const [LIGHT] = MODES
const SHORT = { name: 'short', colorScheme: 'light', viewport: { width: 1280, height: 320 } }
let browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

// 侧栏宽度带过渡：收窄途中悬停，鼠标落点随后落在条目之外，名称说明不会打开，所以等过渡结束再交给用例。
async function collapseSidebar(page) {
  await page.locator('.kxed-panel-sidebar-collapse button').click()
  await page.waitForFunction(() => document.querySelector('.kxed-panel')?.getAttribute('data-kxed-sidebar') === 'collapsed')
  await page.locator('.kxed-panel').evaluate(async (element) => {
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    await Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished))
  })
}

// 桌面折叠后侧栏只剩图标列：每一项仍有可见的图标或首字、按名称可找到，悬停给出带名称的 SDUI Tooltip。
test('a collapsed desktop sidebar keeps every entry visible, named and explained on hover', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    await collapseSidebar(page)
    const entries = await page.evaluate(() =>
      [...document.querySelectorAll('.kxed-panel-sidebar .kxed-navigation .kxed-nav-item')].map((item) => {
        const mark = item.querySelector('.kxed-nav-item-icon, .kxed-nav-initial')
        const box = mark?.getBoundingClientRect()
        return { label: item.querySelector('.kxed-nav-item-label')?.textContent?.trim() || '', mark: !!box && box.width > 0 && box.height > 0 }
      }),
    )
    assert.ok(entries.length > 0, 'the sidebar lists at least one entry')
    assert.deepEqual(
      entries.filter(({ label, mark }) => !label || !mark),
      [],
      'collapsed entries without a visible mark or name',
    )
    const navItems = page.locator('.kxed-panel-sidebar .kxed-nav-item')
    for (const { label } of entries) await page.getByRole('link', { name: label, exact: true }).and(navItems).first().waitFor()
    const first = page.locator('.kxed-panel-sidebar .kxed-nav-tooltip').first()
    await first.locator('.kxed-nav-item').hover()
    const tip = first.locator(':scope > [role="tooltip"]')
    await tip.waitFor()
    assert.equal((await tip.textContent()).trim(), entries[0].label)
    // end 方向的缩放原点贴着触发器一侧：从左到右在面板左缘，从右到左在面板右缘。
    const origin = () => tip.evaluate((panel) => ({ x: parseFloat(getComputedStyle(panel).transformOrigin), width: panel.offsetWidth, direction: getComputedStyle(panel).direction }))
    const ltr = await origin()
    assert.equal(ltr.direction, 'ltr')
    assert.equal(ltr.x, 0)
    await page.mouse.move(LIGHT.viewport.width / 2, 0)
    await tip.waitFor({ state: 'hidden' })
    await page.evaluate(() => (document.documentElement.dir = 'rtl'))
    await first.locator('.kxed-nav-item').hover()
    await tip.waitFor()
    const rtl = await origin()
    assert.equal(rtl.direction, 'rtl')
    assert.ok(Math.abs(rtl.x - rtl.width) < 1, JSON.stringify(rtl))
  })
})

// /panel 的「Order detail」与「Overlays」同首字：折叠后徽记互不相同；Notes 的计数收成条目右上角的圆点，名称说明带计数。
test('a collapsed sidebar tells same-initial entries apart and keeps badges as a corner dot', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await collapseSidebar(page)
    const marks = await page.evaluate(() => [...document.querySelectorAll('.kxed-panel-sidebar .kxed-nav-item .kxed-nav-initial')].map((mark) => mark.textContent))
    assert.ok(marks.includes('Or') && marks.includes('Ov'), JSON.stringify(marks))
    assert.equal(new Set(marks).size, marks.length, `duplicate collapsed marks ${JSON.stringify(marks)}`)
    const dot = await page.evaluate(() => {
      const badge = document.querySelector('.kxed-panel-sidebar .kxed-nav-badge')
      const item = badge.closest('.kxed-nav-item').getBoundingClientRect()
      const box = badge.getBoundingClientRect()
      return { visible: box.width > 0 && box.height > 0, inside: box.left >= item.left && box.right <= item.right && box.top >= item.top && box.bottom <= item.bottom, endHalf: box.left > (item.left + item.right) / 2, topHalf: box.bottom < (item.top + item.bottom) / 2 + box.height, text: badge.textContent }
    })
    assert.deepEqual(dot, { visible: true, inside: true, endHalf: true, topHalf: true, text: '3' })
    const notes = page.locator('.kxed-panel-sidebar .kxed-nav-tooltip').filter({ has: page.locator('.kxed-nav-badge', { hasText: '3' }) })
    await notes.locator('.kxed-nav-item').hover()
    const tip = notes.locator(':scope > [role="tooltip"]')
    await tip.waitFor()
    assert.equal((await tip.textContent()).trim(), 'Notes (3)')
  })
})

// /panel 的 Users 是延迟徽章：首屏只有空壳，推送端 morph 之后徽章与折叠侧栏的名称说明都带上计数。
test('a deferred badge shows the pushed count in the badge and the collapsed name', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    const users = page.locator('.kxed-panel-sidebar .kxed-nav-tooltip').filter({ has: page.locator('a[href="/users"]') })
    assert.equal((await users.locator('.kxed-nav-badge').textContent()).trim(), '')
    await page.getByRole('button', { name: 'Load user count', exact: true }).click()
    await page.waitForFunction(() => document.querySelector('.kxed-panel-sidebar a[href="/users"]')?.closest('.kxed-nav-tooltip')?.querySelector('.kxed-nav-badge')?.textContent.trim() === '23')
    await collapseSidebar(page)
    await users.locator('.kxed-nav-item').hover()
    const tip = users.locator(':scope > [role="tooltip"]')
    await tip.waitFor()
    assert.equal((await tip.textContent()).trim(), 'Users (23)')
  })
})

// 从列表进入子页再经面包屑回到列表，页面回到离开时的滚动位置，不停在页顶。
test('returning to a list through the breadcrumb restores its scroll position', async () => {
  await within(await open(browser, '/notes', SHORT), async (page) => {
    const left = await page.evaluate(() => {
      window.scrollTo(0, document.documentElement.scrollHeight)
      return window.scrollY
    })
    assert.ok(left > 0, 'the list is taller than the viewport')
    // 点滚到底后仍在视口里的末行：点首行时 Playwright 会先把它滚进视口，离开时记下的就不是这个位置。
    await page.locator('.kxed-table a[data-livecell-navigate][href^="/notes/"]').last().click()
    await page.waitForURL((url) => url.pathname !== '/notes')
    await page.locator('.kxed-breadcrumb-link[href="/notes"]').click()
    await page.waitForURL((url) => url.pathname === '/notes')
    await page.waitForFunction((expected) => Math.abs(window.scrollY - expected) <= 1, left)
  })
})
