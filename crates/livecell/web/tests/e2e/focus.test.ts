import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { MODES, axe, launch, open, within } from './support'

// 缺省焦点环是 livecell.css 里特指度为 0 的基础规则：组件自己写的内偏移在 Fly 页面里照样生效，不挂 Fly 的普通链接也有焦点环。只有键盘移动焦点才稳定触发 :focus-visible，所以一律按 Tab 找目标。
const [LIGHT] = MODES
const TAB_LIMIT = 60
let browser: Browser

beforeAll(async () => {
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

function focusedRing(page: Page, selector: string) {
  return page.evaluate((target) => {
    const element = document.activeElement
    if (!element?.matches(target)) return null
    const style = getComputedStyle(element)
    return { style: style.outlineStyle, offset: style.outlineOffset }
  }, selector)
}

async function tabTo(page: Page, selector: string) {
  for (let step = 0; step < TAB_LIMIT; step += 1) {
    await page.keyboard.press('Tab')
    const ring = await focusedRing(page, selector)
    if (ring) return ring
  }
  throw new Error(`Tab never reached ${selector}`)
}

const token = (page: Page, name: string) => page.evaluate((property) => getComputedStyle(document.documentElement).getPropertyValue(property).trim(), name)

it('Fly 导航项保留内偏移的焦点环', async () => {
  await within(await open(browser, '/notes', LIGHT), async (page) => {
    const ring = await tabTo(page, '.kxed-nav-item')
    expect(ring).toStrictEqual({ style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

it('页签保留内偏移的焦点环', async () => {
  await within(await open(browser, '/widgets', LIGHT), async (page) => {
    const ring = await tabTo(page, '.kxed-tab')
    expect(ring).toStrictEqual({ style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

it('用方向键走到的菜单项保留内偏移的焦点环', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await tabTo(page, '.kxed-menu-trigger')
    await page.keyboard.press('Enter')
    await page.waitForFunction(() => document.activeElement?.closest('.kxed-menu-panel'))
    await page.keyboard.press('ArrowDown')
    await page.waitForFunction(() => document.activeElement?.matches('.kxed-menu-panel .kxed-menu-item'))
    const ring = await focusedRing(page, '.kxed-menu-panel .kxed-menu-item')
    expect(ring).toStrictEqual({ style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

const USER_MENU_ITEM = '.kxed-user-menu-panel .kxed-user-menu-items > [role="menuitem"]'

async function openUserMenu(page: Page) {
  await tabTo(page, '.kxed-user-menu-trigger')
  await page.keyboard.press('Enter')
  // Enter 等同点击：焦点落在面板上，方向键再进入首项。
  await page.waitForFunction(() => document.activeElement?.matches('.kxed-user-menu-panel'))
  await page.keyboard.press('ArrowDown')
  await page.waitForFunction((item) => document.activeElement?.matches(item), USER_MENU_ITEM)
}

it('用户菜单里方向键移动焦点，保留内偏移的焦点环', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openUserMenu(page)
    const first = await page.evaluate(() => window.defined(document.activeElement).textContent)
    await page.keyboard.press('ArrowDown')
    await page.waitForFunction(([item, text]: readonly [string, string | null]) => document.activeElement?.matches(item) && document.activeElement.textContent !== text, [USER_MENU_ITEM, first] as const)
    const ring = await focusedRing(page, USER_MENU_ITEM)
    expect(ring).toStrictEqual({ style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
  })
})

it('按 Escape 关闭用户菜单，焦点回到触发键', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openUserMenu(page)
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => document.activeElement?.matches('.kxed-user-menu-trigger'))
    expect(await page.evaluate(() => window.defined(document.activeElement).getAttribute('aria-expanded'))).toBe('false')
  })
})

// foundation 的 /panel 顶栏挂着导航式租户切换器：Acme 是当前租户，条目整页打开 /panel?tenant=<id>。
const TENANT_ITEM = '.kxed-tenant-switcher-panel [role="menuitem"]'
const focusedTenant = (page: Page, name: string) => page.waitForFunction(([item, text]: readonly [string, string]) => document.activeElement?.matches(item) && document.activeElement.textContent === text, [TENANT_ITEM, name] as const)

async function openTenantSwitcher(page: Page) {
  await tabTo(page, '.kxed-tenant-switcher-trigger')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => document.activeElement?.matches('.kxed-tenant-switcher-panel'))
  await page.keyboard.press('ArrowDown')
  await focusedTenant(page, 'Acme')
}

it('租户切换器用方向键漫游、菜单结构有效，按 Escape 归还焦点', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openTenantSwitcher(page)
    await page.keyboard.press('ArrowDown')
    await focusedTenant(page, 'Globex')
    expect(await focusedRing(page, TENANT_ITEM)).toStrictEqual({ style: 'solid', offset: await token(page, '--kxed-focus-offset-inset') })
    expect(await axe(page)).toStrictEqual([])
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => document.activeElement?.matches('.kxed-tenant-switcher-trigger'))
    expect(await page.evaluate(() => window.defined(document.activeElement).getAttribute('aria-expanded'))).toBe('false')
  })
})

it('选择租户后打开它的页面，切换器把它标为当前', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openTenantSwitcher(page)
    await page.keyboard.press('ArrowDown')
    await focusedTenant(page, 'Globex')
    await Promise.all([page.waitForURL('**/panel?tenant=globex'), page.keyboard.press('Enter')])
    await page.waitForFunction(() => document.querySelector('.kxed-tenant-switcher-trigger')?.textContent.includes('Globex'))
    expect(await page.locator('.kxed-tenant-switcher-panel [aria-current="true"]').textContent()).toBe('Globex')
  })
})

it('用户菜单打开时菜单结构有效', async () => {
  await within(await open(browser, '/panel', LIGHT), async (page) => {
    await openUserMenu(page)
    expect(await axe(page)).toStrictEqual([])
  })
})

it('弹窗面板获得焦点时自身不画焦点环', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    await page.getByRole('button', { name: 'Save', exact: true }).focus()
    await page.keyboard.press('Enter')
    const dialog = page.getByRole('dialog', { name: 'Save profile' })
    await dialog.waitFor()
    const style = await dialog.evaluate((panel) => {
      panel.focus()
      return document.activeElement === panel ? getComputedStyle(panel).outlineStyle : null
    })
    expect(style).toBe('none')
  })
})

// Escape 会把焦点移回筛选器，只在收起分组与每页条数下拉时发送。
it('鼠标聚焦时工具条搜索框、分组下拉与每页条数下拉的边框变主色', async () => {
  await within(await open(browser, '/users', LIGHT), async (page) => {
    const primary = await page.evaluate(() => {
      const probe = document.createElement('span')
      probe.style.color = 'var(--kxed-primary)'
      document.body.append(probe)
      const color = getComputedStyle(probe).color
      probe.remove()
      return color
    })
    const controls = ['.kxed-table-toolbar .kxed-table-search', '.kxed-table-toolbar-options .kxed-select-trigger', '.kxed-pagination-select']
    for (const selector of controls) {
      const control = page.locator(selector).first()
      await control.click()
      if ((await control.getAttribute('role')) === 'combobox') await page.keyboard.press('Escape')
      await control.evaluate((element) => Promise.allSettled(element.getAnimations().map((animation) => animation.finished)))
      const border = await control.evaluate((element) => (document.activeElement === element ? getComputedStyle(element).borderTopColor : null))
      expect(border, `${selector} 聚焦时边框为主色`).toBe(primary)
    }
  })
})

it('Fly 之外的普通链接显示缺省焦点环', async () => {
  await within(await open(browser, '/', LIGHT), async (page) => {
    const ring = await tabTo(page, 'a[href="/b"]')
    expect(ring).toStrictEqual({ style: 'solid', offset: await token(page, '--kxed-focus-offset') })
  })
})
