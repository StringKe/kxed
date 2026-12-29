import { readFile } from 'node:fs/promises'
import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { launch } from './support'

// 订单的导出与导入挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// 引用号带时间戳，重复运行不撞唯一约束。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser: Browser

async function signIn(username: string, tenant = 'acme', viewport = { width: 1280, height: 800 }) {
  const context = await browser.newContext({ viewport, locale: 'en', acceptDownloads: true })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
  await Promise.all([page.waitForURL(`**/t/${tenant}/**`), page.locator('form button[type="submit"]').click()])
  return { page, context, close: () => context.close() }
}

// 订单的导出调用了 `in_toolbar()`：在表格工具条右侧选项区，不在页头。
const toolbarExport = (page: Page) => page.locator('.kxed-table-toolbar-options').getByRole('button', { name: 'Export', exact: true })

async function upload(page: Page, name: string, text: string) {
  await page.goto(`${BASE}/t/acme/orders/import`)
  await page.getByRole('heading', { name: 'Import Orders' }).waitFor()
  await page.locator('input[type="file"][name="file"]').setInputFiles({ name, mimeType: 'text/csv', buffer: Buffer.from(text) })
  await Promise.all([page.waitForURL('**/t/acme/orders/import'), page.getByRole('button', { name: 'Import', exact: true }).click()])
}

describe('fly-tenant 订单导出与导入', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('导入后报告创建的行数，并按行号列出每个失败行', async () => {
    const { page, close } = await signIn('alice')
    try {
      const stamp = Date.now()
      const csv = ['reference,title,amount,notes', `IMP-${stamp}-1,Imported one,10,ignored`, `IMP-${stamp}-2,,20,x`, `IMP-${stamp}-3,Imported three,abc,x`, `IMP-${stamp}-4,Imported four,40,x`].join('\n')
      await upload(page, 'orders.csv', csv)
      await page.getByText('2 records imported').waitFor()
      await page.getByText('2 rows were not imported').waitFor()
      await page.getByText(/^Row 3: /).waitFor()
      await page.getByText(/^Row 4: /).waitFor()
      await page.getByText('These columns are not form fields and were ignored: notes').waitFor()
      await Promise.all([page.waitForURL(/\/t\/acme\/orders$/), page.getByRole('link', { name: 'Back to Orders' }).click()])
      await page
        .getByRole('row')
        .filter({ hasText: `IMP-${stamp}-1` })
        .waitFor()
      await page
        .getByRole('row')
        .filter({ hasText: `IMP-${stamp}-4` })
        .waitFor()
      expect(
        await page
          .getByRole('row')
          .filter({ hasText: `IMP-${stamp}-2` })
          .count(),
      ).toBe(0)
    } finally {
      await close()
    }
  })

  it('桌面与手机宽度下导入键与取消键同一行且留有间距', async () => {
    for (const viewport of [
      { width: 1280, height: 800 },
      { width: 375, height: 812 },
    ]) {
      const { page, close } = await signIn('alice', 'acme', viewport)
      try {
        await page.goto(`${BASE}/t/acme/orders/import`)
        const submit = defined(await page.getByRole('button', { name: 'Import', exact: true }).boundingBox(), '导入键')
        const cancel = defined(await page.getByRole('link', { name: 'Cancel', exact: true }).boundingBox(), '取消键')
        const summary = JSON.stringify({ viewport, submit, cancel })
        expect(Math.round(submit.y), summary).toBe(Math.round(cancel.y))
        expect(cancel.x - (submit.x + submit.width) > 0, summary).toBeTruthy()
      } finally {
        await close()
      }
    }
  })

  it('导入页外壳加载脚本：主题偏好生效，账户菜单能打开', async () => {
    const { page, close } = await signIn('alice')
    try {
      await page.evaluate(() => localStorage.setItem('kxed-theme', 'dark'))
      await page.goto(`${BASE}/t/acme/orders/import`)
      await page.getByRole('heading', { name: 'Import Orders' }).waitFor()
      expect((await page.evaluate(() => document.scripts.length)) > 0, '外壳加载 Livecell 脚本').toBeTruthy()
      expect(await page.evaluate(() => document.documentElement.dataset.kxedTheme)).toBe('dark')
      const signOut = page.getByRole('menuitem', { name: 'Sign out', exact: true })
      expect(await signOut.isVisible()).toBe(false)
      await page.locator('.kxed-user-menu button[aria-haspopup]').first().click()
      await signOut.waitFor({ state: 'visible' })
      expect(defined(await signOut.boundingBox(), '退出菜单项').height > 0).toBeTruthy()
    } finally {
      await page.evaluate(() => localStorage.removeItem('kxed-theme'))
      await close()
    }
  })

  it('超过行数上限的文件整个被拒绝', async () => {
    const { page, close } = await signIn('alice')
    try {
      const stamp = Date.now()
      const rows = Array.from({ length: 1001 }, (_, index) => `OVER-${stamp}-${index},Row ${index},1`)
      await upload(page, 'too-many.csv', ['reference,title,amount', ...rows].join('\n'))
      await page.getByText('The file has more than 1,000 rows; split it into smaller files').waitFor()
      await page.goto(`${BASE}/t/acme/orders`)
      expect(
        await page
          .getByRole('row')
          .filter({ hasText: `OVER-${stamp}-0` })
          .count(),
      ).toBe(0)
    } finally {
      await close()
    }
  })

  it('导出把当前列表的可见列下载为 CSV', async () => {
    const { page, close } = await signIn('alice')
    try {
      const reference = `EXP-${Date.now()}`
      await upload(page, 'export.csv', `reference,title,amount\n${reference},Export check,42`)
      await page.getByText(/^1 order imported$/i).waitFor()
      await page.goto(`${BASE}/t/acme/orders`)
      const [download] = await Promise.all([page.waitForEvent('download'), toolbarExport(page).click()])
      const text = await readFile(await download.path(), 'utf8')
      expect(text.startsWith('﻿'), '文件以 UTF-8 BOM 开头，表格软件按 UTF-8 打开').toBeTruthy()
      const [header, ...records] = text.slice(1).split(/\r?\n/)
      expect(header).toBe('Reference,Title,Amount,Shipping,Created by')
      expect(records.some((row) => row.startsWith(`${reference},Export check,42,`))).toBeTruthy()
      expect(download.suggestedFilename().endsWith('.csv')).toBeTruthy()
    } finally {
      await close()
    }
  })

  it('桌面与手机宽度下工具条导出键与搜索框等高、留在视口内并能下载', async () => {
    for (const viewport of [
      { width: 1280, height: 800 },
      { width: 375, height: 812 },
    ]) {
      const { page, close } = await signIn('alice', 'acme', viewport)
      try {
        await page.goto(`${BASE}/t/acme/orders`)
        const exported = toolbarExport(page)
        await exported.waitFor()
        expect(await page.locator('.kxed-resource-page-actions').getByRole('button', { name: 'Export', exact: true }).count()).toBe(0)
        const button = defined(await exported.boundingBox(), '导出键')
        const search = defined(await page.locator('.kxed-table-search').boundingBox(), '搜索框')
        const layout = await page.evaluate(() => ({ client: document.documentElement.clientWidth, scroll: document.documentElement.scrollWidth }))
        const summary = JSON.stringify({ viewport, button, search, layout })
        expect(layout.scroll <= layout.client, summary).toBeTruthy()
        expect(button.x >= 0 && button.x + button.width <= layout.client, summary).toBeTruthy()
        expect(Math.round(button.height), summary).toBe(Math.round(search.height))
        const apart = button.x >= search.x + search.width || search.x >= button.x + button.width || button.y >= search.y + search.height || search.y >= button.y + button.height
        expect(apart, summary).toBeTruthy()
        const [download] = await Promise.all([page.waitForEvent('download'), exported.click()])
        expect(download.suggestedFilename().endsWith('.csv')).toBeTruthy()
      } finally {
        await close()
      }
    }
  })

  it('别的租户访问不到本租户的导出与导入', async () => {
    const { page, close } = await signIn('carol', 'globex')
    try {
      const exported = await page.request.get(`${BASE}/t/acme/orders/export`, { maxRedirects: 0 })
      expect(exported.status()).toBe(403)
      const response = await page.goto(`${BASE}/t/acme/orders/import`)
      expect(response?.status()).toBe(403)
    } finally {
      await close()
    }
  })
})
