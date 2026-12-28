import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { horizontalOverflow, launch } from './support.mjs'

// Panel 顶栏挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
const DESKTOP = { width: 1280, height: 800 }
const PHONE = { width: 375, height: 812 }
// 没有命中时的说明行点出这个搜索框能搜哪些记录，范围只含 viewer 有权的 Resource。
const NOTHING_FOUND = /^No matching records\. You can search: Orders/
let browser

async function signIn(username, tenant = 'acme', viewport = DESKTOP) {
  const context = await browser.newContext({ viewport, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL(tenant ? `**/t/${tenant}/**` : '**/account/profile'), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function createOrder(page, reference) {
  await page.goto(`${BASE}/t/acme/orders/create`)
  await page.locator('input[name$="reference"]').fill(reference)
  await page.locator('input[name$="title"]').fill(`Search check ${reference}`)
  await page.locator('input[name$="amount"]').fill('7')
  await page.getByRole('button', { name: 'Create', exact: true }).click()
  await page.waitForURL((url) => !url.pathname.endsWith('/create'))
}

function searchBox(page) {
  return page.getByRole('combobox', { name: 'Search records' })
}

// 把长度 token 解析成像素：probe 的高度读 var(name)。
function tokenPx(page, name) {
  return page.evaluate((token) => {
    const probe = document.body.appendChild(document.createElement('div'))
    probe.style.height = `var(${token})`
    const px = probe.getBoundingClientRect().height
    probe.remove()
    return px
  }, name)
}

// 顶栏里的三线键、搜索框、铃铛、用户菜单与主题切换。
async function topbarControls(page) {
  const topbar = page.locator('.kxed-panel-topbar')
  const locators = {
    toggle: topbar.locator('.kxed-panel-toggle'),
    search: searchBox(page),
    bell: topbar.getByRole('button', { name: /^Notifications/ }),
    user: topbar.locator('.kxed-user-menu-trigger'),
    theme: topbar.locator('.kxed-theme-switch'),
  }
  const boxes = {}
  for (const [name, locator] of Object.entries(locators)) boxes[name] = await locator.boundingBox()
  return { topbar: await topbar.boundingBox(), boxes }
}

describe('fly-tenant panel topbar', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('global search finds an order by reference and opens it from the keyboard', async () => {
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
      assert.equal(await results.getByRole('option').count(), 1)
      await box.press('ArrowDown')
      await Promise.all([page.waitForURL(/\/t\/acme\/orders\/\d+$/), box.press('Enter')])
      await page.getByRole('heading', { name: reference }).waitFor()
    } finally {
      await close()
    }
  })

  test('another tenant finds nothing and is told so', async () => {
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
      assert.equal(await results.getByRole('option').count(), 0)
      assert.equal(await results.getByText('Orders', { exact: true }).count(), 0)
    } finally {
      await close()
    }
  })

  test('the bell opens the seeded welcome notification and mark all as read clears the count', async () => {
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
      assert.equal(await readAll.getAttribute('data-kxed-disabled'), '')
      assert.equal(await readAll.getAttribute('data-livecell-click'), null)
      assert.equal(await drawer.getByText('Unread', { exact: true }).count(), 0)
      assert.ok(await readAll.evaluate((button) => document.activeElement === button))
      await page.keyboard.press('Escape')
      await drawer.waitFor({ state: 'hidden' })
      assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Notifications')
      await page.reload()
      await page.getByRole('button', { name: 'Notifications', exact: true }).waitFor()
    } finally {
      await close()
    }
  })

  test('topbar controls share one height, and at phone width the topbar takes at most two rows', async () => {
    for (const viewport of [DESKTOP, PHONE]) {
      const { page, close } = await signIn('alice', 'acme', viewport)
      try {
        await page.getByRole('button', { name: /^Notifications/ }).waitFor()
        const { topbar, boxes } = await topbarControls(page)
        const control = await tokenPx(page, '--kxed-control-height-sm')
        const space = await tokenPx(page, '--kxed-space-2')
        const summary = JSON.stringify({ viewport, topbar, boxes, control, space })
        assert.ok(control > 0 && space > 0, summary)
        const { toggle, ...others } = boxes
        for (const box of Object.values(others)) assert.equal(Math.round(box.height), Math.round(control), summary)
        // 两行控件、上下内边距、行距与 1px 底线。
        assert.ok(topbar.height <= 2 * control + 3 * space + 1, summary)
        // 单个租户不显示切换器，手机宽度仍能排在同一行。
        const middle = (box) => Math.round(box.y + box.height / 2)
        // 三线键只在手机宽度出现。它是 Burger sm：线条宽 18px 加 spacing-xs 的 10px，比其余控件矮，垂直居中对齐。
        if (viewport === PHONE) assert.deepEqual([Math.round(toggle.height), middle(toggle)], [28, middle(boxes.bell)], summary)
        else assert.equal(toggle, null, summary)
        assert.equal(middle(boxes.bell), middle(boxes.user), summary)
        assert.equal(middle(boxes.search), middle(boxes.theme), summary)
        assert.equal(await horizontalOverflow(page), 0, summary)
        // 详情页的面包屑带一段长引用号：宽屏留在顶栏里省略，不压到铃铛上；手机宽度只留直接上级与当前项，当前项限宽省略。
        const reference = `TOPBAR-${viewport.width}-${Date.now()}-LONG`
        await createOrder(page, reference)
        await Promise.all([page.waitForURL(/\/t\/acme\/orders\/\d+(\/edit)?$/), page.getByRole('link', { name: reference, exact: true }).click()])
        const crumbs = await page.locator('.kxed-panel-topbar .kxed-breadcrumbs').boundingBox()
        const items = await page.locator('.kxed-panel-topbar :is(.kxed-breadcrumb-link, .kxed-breadcrumb-separator, .kxed-breadcrumb-current)').evaluateAll((nodes) => nodes.map((node) => ({ name: node.className, text: node.textContent, ...node.getBoundingClientRect().toJSON() })))
        const detail = await topbarControls(page)
        const crumbSummary = JSON.stringify({ viewport, crumbs, items, detail })
        assert.ok(items.length >= 3, crumbSummary)
        if (viewport === PHONE) {
          const shown = items.filter((item) => item.width > 0)
          assert.deepEqual(
            shown.map((item) => [item.name, item.text]),
            [
              ['kxed-breadcrumb-link', 'Orders'],
              ['kxed-breadcrumb-separator', '/'],
              ['kxed-breadcrumb-current', reference],
            ],
            crumbSummary,
          )
        } else {
          // 宽屏面包屑可以换行，各段依次排开。
          for (let index = 1; index < items.length; index += 1) assert.ok(items[index - 1].width > 0, crumbSummary)
        }
        // 手机宽度控件折到第二行，面包屑只要在铃铛上方即可。
        assert.ok(crumbs.x + crumbs.width <= detail.boxes.bell.x || crumbs.y + crumbs.height <= detail.boxes.bell.y, crumbSummary)
        assert.ok(detail.topbar.height <= 2 * control + 3 * space + 1, crumbSummary)
        assert.equal(await horizontalOverflow(page), 0, crumbSummary)
      } finally {
        await close()
      }
    }
  })

  test('a tenant switcher leaves room for the logo, navigation and search on narrow screens', async () => {
    // 单租户的种子用户没有切换器，单独创建一个有两个租户的用户，不改变其他用例的登录落点。
    const username = `topbar-${Date.now()}`
    const operator = await signIn('olivia', 'ops')
    try {
      const { page } = operator
      await page.goto(`${BASE}/t/ops/users/create`)
      await page.locator('#username').fill(username)
      await page.locator('#password').fill(PASSWORD)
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
        assert.equal(boxes.bell.width, boxes.bell.height, summary)
        for (const a of Object.values(boxes)) {
          assert.ok(a.width > 0 && a.height > 0 && a.x >= padding && a.x + a.width <= width - padding, summary)
          for (const b of Object.values(boxes)) {
            if (a !== b) assert.ok(a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y, summary)
          }
        }
        const search = searchBox(page)
        await search.click()
        const expanded = await search.boundingBox()
        assert.ok(expanded.width > width * 0.8 && expanded.y === boxes.search.y, summary)
        await page.getByRole('heading', { name: 'Orders', exact: true }).click()
        await switcher.click()
        await page.locator('.kxed-tenant-switcher-panel').getByText('Orchid Labs').waitFor()
        await page.keyboard.press('Escape')
        assert.equal(await horizontalOverflow(page), 0, summary)
      }
    } finally {
      await close()
    }
  })

  test('the notification drawer puts the time above the entry and keeps view and mark as read on one row', async () => {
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
        const timeline = await drawer.locator('.kxed-timeline').boundingBox()
        const label = await entry.locator('.kxed-timeline-label').boundingBox()
        const content = await entry.locator('.kxed-timeline-content').boundingBox()
        const view = await entry.getByRole('link', { name: 'View', exact: true }).boundingBox()
        const read = await entry.getByRole('button', { name: 'Mark as read', exact: true }).boundingBox()
        const summary = JSON.stringify({ viewport, timeline, label, content, view, read })
        assert.ok(label.y + label.height <= content.y + 1, summary)
        assert.ok(content.width >= 0.8 * timeline.width, summary)
        assert.equal(Math.round(view.y), Math.round(read.y), summary)
        assert.equal(Math.round(view.height), Math.round(read.height), summary)
        assert.ok(read.x > view.x + view.width, summary)
        assert.ok(timeline.x + timeline.width <= viewport.width, summary)
      } finally {
        await close()
      }
    }
  })

  test('the notification drawer and the user menu sit above the fixed columns of the orders table', async () => {
    // 只有 carol 的站内信会被标为已读；alice 是管理员，订单行带删除，操作列才固定在行尾（bob 没有行操作，列表不生成操作列）。
    const covered = (locator) =>
      locator.evaluate((target) => {
        const box = target.getBoundingClientRect()
        const points = [0.1, 0.5, 0.9].flatMap((x) => [0.2, 0.5, 0.8].map((y) => [box.left + box.width * x, box.top + box.height * y]))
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
        assert.equal(await actionCell.evaluate((cell) => getComputedStyle(cell).position), viewport === PHONE ? 'static' : 'sticky')
        await page.getByRole('button', { name: /^Notifications/ }).click()
        await page.getByRole('dialog', { name: 'Notifications' }).getByText('Welcome to the order back office').waitFor()
        await page.waitForFunction(() => {
          const root = document.querySelector('.kxed-drawer:has(.kxed-fly-inbox)')
          return root && !root.classList.contains('kxed-drawer-enter') && !root.classList.contains('kxed-drawer-hidden')
        })
        const drawer = page.getByRole('dialog', { name: 'Notifications' })
        await drawer.evaluate((element) => Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished)))
        const hits = await covered(drawer)
        assert.ok(hits.length > 0 && hits.every((hit) => hit.inside), JSON.stringify({ viewport, hits }))
        assert.ok(await drawer.evaluate((panel) => panel.contains(document.activeElement)))
        await page.keyboard.press('Escape')
        await drawer.waitFor({ state: 'hidden' })
        assert.ok(await page.getByRole('button', { name: /^Notifications/ }).evaluate((bell) => document.activeElement === bell))
        await page.locator('.kxed-user-menu-trigger').click()
        await page.getByRole('menuitem', { name: 'Sign out', exact: true }).waitFor()
        const menuPanel = page.locator('.kxed-user-menu [role="menu"]')
        assert.match(await menuPanel.innerText(), /Administrator/)
        await menuPanel.evaluate((element) => Promise.allSettled(element.getAnimations({ subtree: true }).map((animation) => animation.finished)))
        const menu = await covered(menuPanel)
        assert.ok(menu.length > 0 && menu.every((hit) => hit.inside), JSON.stringify({ viewport, menu }))
      } finally {
        await close()
      }
    }
  })

  test('escape closes the result panel and keeps the term', async () => {
    const { page, close } = await signIn('bob')
    try {
      const box = searchBox(page)
      await box.fill('no-such-order-anywhere')
      const results = page.getByRole('listbox')
      await results.getByText(NOTHING_FOUND).waitFor()
      await box.press('Escape')
      await results.waitFor({ state: 'hidden' })
      assert.equal(await box.inputValue(), 'no-such-order-anywhere')
    } finally {
      await close()
    }
  })
})
