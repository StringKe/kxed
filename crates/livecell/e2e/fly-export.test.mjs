import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// 订单的导出与导入挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// 引用号带时间戳，重复运行不撞唯一约束。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser

async function signIn(username, tenant = 'acme', viewport = { width: 1280, height: 800 }) {
  const context = await browser.newContext({ viewport, locale: 'en', acceptDownloads: true })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL(`**/t/${tenant}/**`), page.locator('form button[type="submit"]').click()])
  return { page, context, close: () => context.close() }
}

// 订单的导出调用了 `in_toolbar()`：在表格工具条右侧选项区，不在页头。
const toolbarExport = (page) => page.locator('.kxed-table-toolbar-options').getByRole('button', { name: 'Export', exact: true })

async function upload(page, name, text) {
  await page.goto(`${BASE}/t/acme/orders/import`)
  await page.getByRole('heading', { name: 'Import Orders' }).waitFor()
  await page.locator('input[type="file"][name="file"]').setInputFiles({ name, mimeType: 'text/csv', buffer: Buffer.from(text) })
  await Promise.all([page.waitForURL('**/t/acme/orders/import'), page.getByRole('button', { name: 'Import', exact: true }).click()])
}

describe('fly-tenant order export and import', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('an import reports the created rows and every failed row by its line number', async () => {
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
      assert.equal(
        await page
          .getByRole('row')
          .filter({ hasText: `IMP-${stamp}-2` })
          .count(),
        0,
      )
    } finally {
      await close()
    }
  })

  test('the import and cancel buttons sit on one row with a gap at desktop and phone widths', async () => {
    for (const viewport of [
      { width: 1280, height: 800 },
      { width: 375, height: 812 },
    ]) {
      const { page, close } = await signIn('alice', 'acme', viewport)
      try {
        await page.goto(`${BASE}/t/acme/orders/import`)
        const submit = await page.getByRole('button', { name: 'Import', exact: true }).boundingBox()
        const cancel = await page.getByRole('link', { name: 'Cancel', exact: true }).boundingBox()
        const summary = JSON.stringify({ viewport, submit, cancel })
        assert.equal(Math.round(submit.y), Math.round(cancel.y), summary)
        assert.ok(cancel.x - (submit.x + submit.width) > 0, summary)
      } finally {
        await close()
      }
    }
  })

  test('the import page shell loads its scripts: the theme preference applies and the account menu opens', async () => {
    const { page, close } = await signIn('alice')
    try {
      await page.evaluate(() => localStorage.setItem('kxed-theme', 'dark'))
      await page.goto(`${BASE}/t/acme/orders/import`)
      await page.getByRole('heading', { name: 'Import Orders' }).waitFor()
      assert.ok((await page.evaluate(() => document.scripts.length)) > 0, 'the shell loads the Livecell scripts')
      assert.equal(await page.evaluate(() => document.documentElement.dataset.kxedTheme), 'dark')
      const signOut = page.getByRole('menuitem', { name: 'Sign out', exact: true })
      assert.equal(await signOut.isVisible(), false)
      await page.locator('.kxed-user-menu button[aria-haspopup]').first().click()
      await signOut.waitFor({ state: 'visible' })
      assert.ok((await signOut.boundingBox()).height > 0)
    } finally {
      await page.evaluate(() => localStorage.removeItem('kxed-theme'))
      await close()
    }
  })

  test('a file over the row limit is rejected as a whole', async () => {
    const { page, close } = await signIn('alice')
    try {
      const stamp = Date.now()
      const rows = Array.from({ length: 1001 }, (_, index) => `OVER-${stamp}-${index},Row ${index},1`)
      await upload(page, 'too-many.csv', ['reference,title,amount', ...rows].join('\n'))
      await page.getByText('The file has more than 1,000 rows; split it into smaller files').waitFor()
      await page.goto(`${BASE}/t/acme/orders`)
      assert.equal(
        await page
          .getByRole('row')
          .filter({ hasText: `OVER-${stamp}-0` })
          .count(),
        0,
      )
    } finally {
      await close()
    }
  })

  test('export downloads the visible columns of the current list as CSV', async () => {
    const { page, close } = await signIn('alice')
    try {
      const reference = `EXP-${Date.now()}`
      await upload(page, 'export.csv', `reference,title,amount\n${reference},Export check,42`)
      await page.getByText(/^1 order imported$/i).waitFor()
      await page.goto(`${BASE}/t/acme/orders`)
      const [download] = await Promise.all([page.waitForEvent('download'), toolbarExport(page).click()])
      const text = await readFile(await download.path(), 'utf8')
      assert.ok(text.startsWith('﻿'), 'the file starts with a UTF-8 BOM so spreadsheets open it as UTF-8')
      const [header, ...records] = text.slice(1).split(/\r?\n/)
      assert.equal(header, 'Reference,Title,Amount,Shipping,Created by')
      assert.ok(records.some((row) => row.startsWith(`${reference},Export check,42,`)))
      assert.ok(download.suggestedFilename().endsWith('.csv'))
    } finally {
      await close()
    }
  })

  test('the toolbar export matches the search box height, stays inside the viewport and downloads at desktop and phone widths', async () => {
    for (const viewport of [
      { width: 1280, height: 800 },
      { width: 375, height: 812 },
    ]) {
      const { page, close } = await signIn('alice', 'acme', viewport)
      try {
        await page.goto(`${BASE}/t/acme/orders`)
        const exported = toolbarExport(page)
        await exported.waitFor()
        assert.equal(await page.locator('.kxed-resource-page-actions').getByRole('button', { name: 'Export', exact: true }).count(), 0)
        const button = await exported.boundingBox()
        const search = await page.locator('.kxed-table-search').boundingBox()
        const layout = await page.evaluate(() => ({ client: document.documentElement.clientWidth, scroll: document.documentElement.scrollWidth }))
        const summary = JSON.stringify({ viewport, button, search, layout })
        assert.ok(layout.scroll <= layout.client, summary)
        assert.ok(button.x >= 0 && button.x + button.width <= layout.client, summary)
        assert.equal(Math.round(button.height), Math.round(search.height), summary)
        const apart = button.x >= search.x + search.width || search.x >= button.x + button.width || button.y >= search.y + search.height || search.y >= button.y + button.height
        assert.ok(apart, summary)
        const [download] = await Promise.all([page.waitForEvent('download'), exported.click()])
        assert.ok(download.suggestedFilename().endsWith('.csv'))
      } finally {
        await close()
      }
    }
  })

  test('another tenant cannot reach the export or import of this tenant', async () => {
    const { page, close } = await signIn('carol', 'globex')
    try {
      const exported = await page.request.get(`${BASE}/t/acme/orders/export`, { maxRedirects: 0 })
      assert.equal(exported.status(), 403)
      const response = await page.goto(`${BASE}/t/acme/orders/import`)
      assert.equal(response.status(), 403)
    } finally {
      await close()
    }
  })
})
