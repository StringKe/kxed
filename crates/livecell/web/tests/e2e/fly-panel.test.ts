import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Locator, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { horizontalOverflow, launch } from './support'

type Box = Awaited<ReturnType<Locator['boundingBox']>>

interface Crumb {
  name: unknown
  text: unknown
  width: number
}

// Panel 顶栏挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const DESKTOP = { width: 1280, height: 800 }
const PHONE = { width: 375, height: 812 }
// 没有命中时的说明行点出这个搜索框能搜哪些记录，范围只含 viewer 有权的 Resource。
const NOTHING_FOUND = /^No matching records\. You can search: Orders/
let browser: Browser

async function signIn(username: string, tenant: string | null = 'acme', viewport = DESKTOP) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
  await Promise.all([page.waitForURL(tenant ? `**/t/${tenant}/**` : '**/account/profile'), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function createOrder(page: Page, reference: string) {
  await page.goto(`${BASE}/t/acme/orders/create`)
  await page.locator('input[name$="reference"]').fill(reference)
  await page.locator('input[name$="title"]').fill(`Search check ${reference}`)
  await page.locator('input[name$="amount"]').fill('7')
  await page.getByRole('button', { name: 'Create', exact: true }).click()
  await page.waitForURL((url) => !url.pathname.endsWith('/create'))
}

function searchBox(page: Page) {
  return page.getByRole('combobox', { name: 'Search records' })
}

// 把长度 token 解析成像素：probe 的高度读 var(name)。
function tokenPx(page: Page, name: string) {
  return page.evaluate((token) => {
    const probe = document.body.appendChild(document.createElement('div'))
    probe.style.height = `var(${token})`
    const px = probe.getBoundingClientRect().height
    probe.remove()
    return px
  }, name)
}

// 顶栏里的三线键、搜索框、铃铛、用户菜单与主题切换。
async function topbarControls(page: Page) {
  const topbar = page.locator('.kxed-panel-topbar')
  const locators = {
    toggle: topbar.locator('.kxed-panel-toggle'),
    search: searchBox(page),
    bell: topbar.getByRole('button', { name: /^Notifications/ }),
    user: topbar.locator('.kxed-user-menu-trigger'),
    theme: topbar.locator('.kxed-theme-switch'),
  }
  const boxes: Record<string, Box> = {}
  for (const [name, locator] of Object.entries(locators)) boxes[name] = await locator.boundingBox()
  return { topbar: defined(await topbar.boundingBox(), '顶栏'), boxes }
}

describe('fly-tenant 面板顶栏', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('全局搜索按引用号找到订单，并用键盘打开', async () => {
    const { page, close } = await signIn('alice')
    try {
      const reference = `FIND-${Date.now()}`
      await createOrder(page, reference)
      // 首页注册在 `/t/{tenant}`，带结尾斜杠的地址不是同一条路由。
      await page.goto(`${BASE}/t/acme`)
      const box = searchBox(page)
      await box.fill('F')
      await page.getByText('Keep typing to search').waitFor()
      await box.fill(reference)
      const results = page.getByRole('listbox')
      await results.getByText('Orders', { exact: true }).waitFor()
      const hit = results.getByRole('option', { name: reference })
      await hit.waitFor()
      expect(await results.getByRole('option').count()).toBe(1)
      await box.press('ArrowDown')
      await Promise.all([page.waitForURL(/\/t\/acme\/orders\/\d+$/), box.press('Enter')])
      await page.getByRole('heading', { name: reference }).waitFor()
    } finally {
      await close()
    }
  })

  it('别的租户搜不到结果并看到说明', async () => {
    const admin = await signIn('alice')
    const reference = `HIDDEN-${Date.now()}`
    try {
      await createOrder(admin.page, reference)
    } finally {
      await admin.close()
    }
    const { page, close } = await signIn('carol', 'globex')
    try {
      await searchBox(page).fill(reference)
      const results = page.getByRole('listbox')
      await results.getByText(NOTHING_FOUND).waitFor()
      expect(await results.getByRole('option').count()).toBe(0)
      expect(await results.getByText('Orders', { exact: true }).count()).toBe(0)
    } finally {
      await close()
    }
  })

  it('铃铛打开种子里的欢迎通知，全部标为已读后计数清掉', async () => {
    // 种子给每个账户写一条欢迎站内信；只有这个用例动 carol 的站内信。
    const { page, close } = await signIn('carol', 'globex')
    try {
      const bell = page.getByRole('button', { name: /^Notifications, \d+ unread$/ })
      await bell.waitFor()
      await bell.click()
      const drawer = page.getByRole('dialog', { name: 'Notifications' })
      await drawer.getByText('Welcome to the order back office').waitFor()
      await drawer.getByText('Unread', { exact: true }).first().waitFor()
      await drawer.getByRole('button', { name: 'Mark all as read' }).click()
      await page.getByRole('button', { name: 'Notifications', exact: true }).waitFor()
      // 按钮留在原处变为不可用，焦点不会因为它被移除而落到 body；它的 aria-disabled 由 runtime 忙碌态在命令结束时复原，所以看 data-kxed-disabled。
      const readAll = drawer.getByRole('button', { name: 'Mark all as read' })
      expect(await readAll.getAttribute('data-kxed-disabled')).toBe('')
      expect(await readAll.getAttribute('data-livecell-click')).toBe(null)
      expect(await drawer.getByText('Unread', { exact: true }).count()).toBe(0)
      expect(await readAll.evaluate((button) => document.activeElement === button)).toBeTruthy()
      await page.keyboard.press('Escape')
      await drawer.waitFor({ state: 'hidden' })
      expect(await page.evaluate(() => document.activeElement?.getAttribute('aria-label'))).toBe('Notifications')
      await page.reload()
      await page.getByRole('button', { name: 'Notifications', exact: true }).waitFor()
    } finally {
      await close()
    }
  })

  it('顶栏控件等高，手机宽度下顶栏最多占两行', async () => {
    for (const viewport of [DESKTOP, PHONE]) {
      const { page, close } = await signIn('alice', 'acme', viewport)
      try {
        await page.getByRole('button', { name: /^Notifications/ }).waitFor()
        const { topbar, boxes } = await topbarControls(page)
        const control = await tokenPx(page, '--kxed-control-height-sm')
        const space = await tokenPx(page, '--kxed-space-2')
        const summary = JSON.stringify({ viewport, topbar, boxes, control, space })
        expect(control > 0 && space > 0, summary).toBeTruthy()
        const { toggle, ...others } = boxes
        for (const box of Object.values(others)) expect(Math.round(defined(box, '顶栏控件').height), summary).toBe(Math.round(control))
        // 两行控件、上下内边距、行距与 1px 底线。
        expect(topbar.height <= 2 * control + 3 * space + 1, summary).toBeTruthy()
        // 单个租户不显示切换器，手机宽度仍能排在同一行。
        const middle = (box: Box | undefined) => {
          const { y, height } = defined(box, '顶栏控件')
          return Math.round(y + height / 2)
        }
        // 三线键只在手机宽度出现。它是 Burger sm：线条宽 18px 加 spacing-xs 的 10px，比其余控件矮，垂直居中对齐。
        if (viewport === PHONE) expect([Math.round(defined(toggle, '三线键').height), middle(toggle)], summary).toStrictEqual([28, middle(boxes.bell)])
        else expect(toggle, summary).toBe(null)
        expect(middle(boxes.bell), summary).toBe(middle(boxes.user))
        expect(middle(boxes.search), summary).toBe(middle(boxes.theme))
        expect(await horizontalOverflow(page), summary).toBe(0)
        // 详情页的面包屑带一段长引用号：宽屏留在顶栏里省略，不压到铃铛上；手机宽度只留直接上级与当前项，当前项限宽省略。
        const reference = `TOPBAR-${viewport.width}-${Date.now()}-LONG`
        await createOrder(page, reference)
        await Promise.all([page.waitForURL(/\/t\/acme\/orders\/\d+(\/edit)?$/), page.getByRole('link', { name: reference, exact: true }).click()])
        const crumbs = defined(await page.locator('.kxed-panel-topbar .kxed-breadcrumbs').boundingBox(), '面包屑')
        const items = await page.locator('.kxed-panel-topbar :is(.kxed-breadcrumb-link, .kxed-breadcrumb-separator, .kxed-breadcrumb-current)').evaluateAll((nodes) => nodes.map((node): Crumb => ({ name: node.className, text: node.textContent, ...node.getBoundingClientRect().toJSON() })))
        const detail = await topbarControls(page)
        const crumbSummary = JSON.stringify({ viewport, crumbs, items, detail })
        expect(items.length >= 3, crumbSummary).toBeTruthy()
        if (viewport === PHONE) {
          const shown = items.filter((item) => item.width > 0)
          expect(
            shown.map((item) => [item.name, item.text]),
            crumbSummary,
          ).toStrictEqual([
            ['kxed-breadcrumb-link', 'Orders'],
            ['kxed-breadcrumb-separator', '/'],
            ['kxed-breadcrumb-current', reference],
          ])
        } else {
          // 宽屏面包屑可以换行，各段依次排开。
          for (let index = 1; index < items.length; index += 1) expect(defined(items[index - 1]).width > 0, crumbSummary).toBeTruthy()
        }
        // 手机宽度控件折到第二行，面包屑只要在铃铛上方即可。
        const bell = defined(detail.boxes.bell, '铃铛')
        expect(crumbs.x + crumbs.width <= bell.x || crumbs.y + crumbs.height <= bell.y, crumbSummary).toBeTruthy()
        expect(detail.topbar.height <= 2 * control + 3 * space + 1, crumbSummary).toBeTruthy()
        expect(await horizontalOverflow(page), crumbSummary).toBe(0)
      } finally {
        await close()
      }
    }
  })

  it('窄屏上有租户切换器时 logo、导航键与搜索框仍放得下', async () => {
    // 单租户的种子用户没有切换器，单独创建一个有两个租户的用户，不改变其他用例的登录落点。
    const username = `topbar-${Date.now()}`
    const operator = await signIn('olivia', 'ops')
    try {
      const { page } = operator
      await page.goto(`${BASE}/t/ops/users/create`)
      await page.locator('#username').fill(username)
      await page.locator('#password').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
      await page.locator('button[data-livecell-click="$resource.save"]').click()
      await page.waitForURL((url) => url.pathname !== '/t/ops/users/create')
      for (const suffix of ['Studio', 'Labs']) {
        await page.goto(`${BASE}/t/ops/tenants/create`)
        await page.locator('#id').fill(`${username}-${suffix.toLowerCase()}`)
        await page.locator('#name').fill(`Orchid ${suffix}`)
        await page.locator('#username').fill(username)
        await page.getByRole('button', { name: 'Create', exact: true }).click()
        await page.waitForURL((url) => url.pathname !== '/t/ops/tenants/create')
      }
    } finally {
      await operator.close()
    }

    const { page, close } = await signIn(username, null, PHONE)
    try {
      await page.getByRole('button', { name: 'Switch to Orchid Studio' }).click()
      await page.waitForURL(`**/t/${username}-studio/orders`)
      const switcher = page.locator('.kxed-tenant-switcher-trigger')
      await switcher.waitFor()
      for (const width of [320, PHONE.width]) {
        await page.setViewportSize({ ...PHONE, width })
        const { topbar, boxes } = await topbarControls(page)
        boxes.logo = await page.locator('.kxed-panel-topbar .kxed-brand-logo').boundingBox()
        boxes.tenant = await switcher.boundingBox()
        const padding = await tokenPx(page, '--kxed-space-3')
        const summary = JSON.stringify({ width, topbar, padding, boxes })
        const bell = defined(boxes.bell, '铃铛')
        expect(bell.width, summary).toBe(bell.height)
        const rects = Object.values(boxes).map((box) => defined(box, '顶栏控件'))
        for (const a of rects) {
          expect(a.width > 0 && a.height > 0 && a.x >= padding && a.x + a.width <= width - padding, summary).toBeTruthy()
          for (const b of rects) {
            if (a !== b) expect(a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y, summary).toBeTruthy()
          }
        }
        const search = searchBox(page)
        await search.click()
        const expanded = defined(await search.boundingBox(), '搜索框')
        expect(expanded.width > width * 0.8 && expanded.y === boxes.search?.y, summary).toBeTruthy()
        await page.getByRole('heading', { name: 'Orders', exact: true }).click()
        await switcher.click()
        await page.locator('.kxed-tenant-switcher-panel').getByText('Orchid Labs').waitFor()
        await page.keyboard.press('Escape')
        expect(await horizontalOverflow(page), summary).toBe(0)
      }
    } finally {
      await close()
    }
  })

  it('通知抽屉里时间排在条目上方，查看与标为已读同一行', async () => {
    // 只有 carol 的站内信会被标为已读，bob 的欢迎站内信一直未读。
    for (const viewport of [DESKTOP, PHONE]) {
      const { page, close } = await signIn('bob', 'acme', viewport)
      try {
        await page.getByRole('button', { name: /^Notifications, \d+ unread$/ }).click()
        const drawer = page.getByRole('dialog', { name: 'Notifications' })
        const entry = drawer.locator('.kxed-timeline-item').filter({ hasText: 'Welcome to the order back office' })
        await entry.waitFor()
        // 面板从视口右缘滑入：滑入途中逐个取位置，各元素落在不同帧上，等进入过渡结束再量。
        await page.waitForFunction(() => {
          const root = document.querySelector('.kxed-drawer:has(.kxed-fly-inbox)')
          return root && !root.classList.contains('kxed-drawer-enter') && !root.classList.contains('kxed-drawer-hidden')
        })
        await drawer.evaluate((element) => Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished)))
        const timeline = defined(await drawer.locator('.kxed-timeline').boundingBox(), '时间线')
        const label = defined(await entry.locator('.kxed-timeline-label').boundingBox(), '时间')
        const content = defined(await entry.locator('.kxed-timeline-content').boundingBox(), '条目内容')
        const view = defined(await entry.getByRole('link', { name: 'View', exact: true }).boundingBox(), '查看')
        const read = defined(await entry.getByRole('button', { name: 'Mark as read', exact: true }).boundingBox(), '标为已读')
        const summary = JSON.stringify({ viewport, timeline, label, content, view, read })
        expect(label.y + label.height <= content.y + 1, summary).toBeTruthy()
        expect(content.width >= 0.8 * timeline.width, summary).toBeTruthy()
        expect(Math.round(view.y), summary).toBe(Math.round(read.y))
        expect(Math.round(view.height), summary).toBe(Math.round(read.height))
        expect(read.x > view.x + view.width, summary).toBeTruthy()
        expect(timeline.x + timeline.width <= viewport.width, summary).toBeTruthy()
      } finally {
        await close()
      }
    }
  })

  it('通知抽屉与用户菜单盖在订单表格的固定列之上', async () => {
    // 只有 carol 的站内信会被标为已读；alice 是管理员，订单行带删除，操作列才固定在行尾（bob 没有行操作，列表不生成操作列）。
    const covered = (locator: Locator) =>
      locator.evaluate((target) => {
        const box = target.getBoundingClientRect()
        const points = [0.1, 0.5, 0.9].flatMap((x) => [0.2, 0.5, 0.8].map((y): [number, number] => [box.left + box.width * x, box.top + box.height * y]))
        return points
          .filter(([x, y]) => x >= 0 && y >= 0 && x < innerWidth && y < innerHeight)
          .map(([x, y]) => {
            const hit = document.elementFromPoint(x, y)
            return { x: Math.round(x), y: Math.round(y), inside: Boolean(hit && target.contains(hit)), hit: hit?.className?.toString() }
          })
      })
    for (const viewport of [DESKTOP, PHONE]) {
      const { page, close } = await signIn('alice', 'acme', viewport)
      try {
        if (viewport === DESKTOP) await createOrder(page, `OVERLAY-${Date.now()}`)
        await page.goto(`${BASE}/t/acme/orders`)
        // 手机宽度的表格改成卡片堆叠，操作列不再固定；宽屏的操作列才是粘在行尾的固定列。
        const actionCell = page.locator('tbody .kxed-table-fixed-end').first()
        await actionCell.waitFor()
        expect(await actionCell.evaluate((cell) => getComputedStyle(cell).position)).toBe(viewport === PHONE ? 'static' : 'sticky')
        await page.getByRole('button', { name: /^Notifications/ }).click()
        await page.getByRole('dialog', { name: 'Notifications' }).getByText('Welcome to the order back office').waitFor()
        await page.waitForFunction(() => {
          const root = document.querySelector('.kxed-drawer:has(.kxed-fly-inbox)')
          return root && !root.classList.contains('kxed-drawer-enter') && !root.classList.contains('kxed-drawer-hidden')
        })
        const drawer = page.getByRole('dialog', { name: 'Notifications' })
        await drawer.evaluate((element) => Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished)))
        const hits = await covered(drawer)
        expect(hits.length > 0 && hits.every((hit) => hit.inside), JSON.stringify({ viewport, hits })).toBeTruthy()
        expect(await drawer.evaluate((panel) => panel.contains(document.activeElement))).toBeTruthy()
        await page.keyboard.press('Escape')
        await drawer.waitFor({ state: 'hidden' })
        expect(await page.getByRole('button', { name: /^Notifications/ }).evaluate((bell) => document.activeElement === bell)).toBeTruthy()
        await page.locator('.kxed-user-menu-trigger').click()
        await page.getByRole('menuitem', { name: 'Sign out', exact: true }).waitFor()
        const menuPanel = page.locator('.kxed-user-menu [role="menu"]')
        expect(await menuPanel.innerText()).toMatch(/Administrator/)
        await menuPanel.evaluate((element) => Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished)))
        const menu = await covered(menuPanel)
        expect(menu.length > 0 && menu.every((hit) => hit.inside), JSON.stringify({ viewport, menu })).toBeTruthy()
      } finally {
        await close()
      }
    }
  })

  it('按 Escape 关闭结果浮层并保留搜索词', async () => {
    const { page, close } = await signIn('bob')
    try {
      const box = searchBox(page)
      await box.fill('no-such-order-anywhere')
      const results = page.getByRole('listbox')
      await results.getByText(NOTHING_FOUND).waitFor()
      await box.press('Escape')
      await results.waitFor({ state: 'hidden' })
      expect(await box.inputValue()).toBe('no-such-order-anywhere')
    } finally {
      await close()
    }
  })
})
