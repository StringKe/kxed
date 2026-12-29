import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/wire'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

const hash = '0123456789abcdef'
const key = `script:file:assets/kxed-form-widgets.js:${hash}`
const url = `/custom/assets/${hash}/kxed-form-widgets.js`
const componentKey = `script:file:assets/kxed-sdui-components.js:${hash}`
const componentUrl = `/custom/assets/${hash}/kxed-sdui-components.js`
const capabilities = { protocol: 1, transport: ['get', 'post'] }
let browser: Browser
let widgets: string
let components: string

beforeAll(async () => {
  browser = await launchBrowser()
  widgets = await bundle('src/entries/form-widgets.ts')
  components = await bundle('src/entries/sdui-components.ts')
})

afterAll(async () => {
  await browser?.close()
})

async function openForm(fields: string, sibling = '', script = '', sdui?: string) {
  const body = `<main id="lc-p" data-livecell-bundles="form-widgets:${hash} sdui-components:${hash}" data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
    <form data-livecell-submit="save">${fields}<button type="submit" data-livecell-validate>保存</button></form>${sibling}
  </main>`
  const opened = await openPage(browser, body, {
    runtime: false,
    head: `<script defer src="/runtime.js"></script><script defer src="${url}" data-kxed-asset="${key}" data-kxed-asset-order="before_alpine"></script>` + (sdui === undefined ? '' : `<script defer src="${componentUrl}" data-kxed-asset="${componentKey}" data-kxed-asset-order="before_alpine"></script>`),
    files: {
      '/custom': { type: 'application/json', body: JSON.stringify(capabilities) },
      [url]: { type: 'text/javascript', body: script },
      [componentUrl]: { type: 'text/javascript', body: sdui ?? '' },
    },
  })
  const { page } = opened
  const writes: WireMessage[] = []
  const downloads: string[] = []
  await page.route(`**${url}`, (route) => {
    downloads.push(new URL(route.request().url()).pathname)
    return route.fulfill({ contentType: 'text/javascript', body: widgets })
  })
  await page.route('**/custom', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: capabilities })
    const request: WireMessage = route.request().postDataJSON()
    writes.push(request)
    return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + writes.length, event_id: request.event_id, returns: [], assets: [], effects: [] } })
  })
  return { ...opened, writes, downloads }
}

function carrier(name: string, value: string) {
  return `<input id="${name}-value" type="text" name="${name}" value="${value}" hidden data-kxed-carrier data-livecell-bind="field:${name}">`
}

const phone = `<div data-livecell-field="phone"><div class="kxed-input-wrap">
  <input id="phone" type="text" value="138 0000 0000" maxlength="13" data-livecell-mask="999 9999 9999" data-kxed-mask-unmasked>
  ${carrier('phone', '13800000000')}
</div></div>`
const pin = `<div data-livecell-field="pin"><div role="group" data-livecell-pin="number" data-kxed-pin-length="4">
  ${Array.from('1234', (digit, index) => `<input id="pin-${index}" type="text" data-kxed-pin-index="${index}" value="${digit}">`).join('')}
  ${carrier('pin', '1234')}
</div></div>`
const range = `<div data-livecell-field="stay"><div data-livecell-date-range x-data="kxedPicker()">
  <div class="kxed-input-wrap"><div class="kxed-date-range">
    <input id="start" type="text" data-kxed-range-part="start" value="2026-04-01">
    <input id="end" type="text" data-kxed-range-part="end" value="2026-04-30">
  </div></div>
  ${carrier('stay', '2026-04-01/2026-04-30')}
</div></div>`

async function save(page: Page, writes: WireMessage[], path: string, value: unknown) {
  await page.getByRole('button', { name: '保存' }).click()
  await page.locator('[data-livecell-revision="2"]').waitFor()
  expect(writes.length).toBe(1)
  expect(writes[0].calls.map((call) => call.method)).toStrictEqual(['save'])
  expect(writes[0].updates).toStrictEqual([{ path, value }])
}

for (const [name, fields, oldValue, edits, expected] of [
  ['phone', phone, '13800000000', [['#phone', '13912345678']], '13912345678'],
  [
    'pin',
    pin,
    '1234',
    [
      ['#pin-0', '8'],
      ['#pin-2', '0'],
    ],
    '8204',
  ],
] satisfies [string, string, string, [string, string][], string][]) {
  it(`widgets 脚本为空时 ${name} 拦下带旧值的保存，原地重试后送出改过的值`, async () => {
    const { page, writes, downloads, close, failures } = await openForm(fields)
    try {
      const ready = page.locator(`script[data-kxed-asset="${key}"][data-kxed-ready]`)
      expect(await page.locator(`script[src="${url}"]`).count()).toBe(1)
      expect(await ready.count()).toBe(0)
      for (const [selector, value] of edits) await page.fill(selector, value)
      expect(await page.inputValue(`#${name}-value`)).toBe(oldValue)
      expect(downloads).toStrictEqual([])
      await page.getByRole('button', { name: '保存' }).click()
      const dialog = page.getByRole('alertdialog')
      await dialog.waitFor()
      expect(await dialog.innerText()).toMatch(/try again/i)
      await ready.waitFor({ state: 'attached' })
      expect(await ready.getAttribute('data-kxed-asset-order')).toBe('before_alpine')
      expect(downloads).toStrictEqual([url])
      expect(writes).toStrictEqual([])
      await dialog.getByRole('button').click()
      for (const [selector, value] of edits) expect(await page.inputValue(selector)).toBe(value)
      await save(page, writes, `field:${name}`, expected)
      expect(await page.inputValue(`#${name}-value`)).toBe(expected)
      if (name === 'phone') expect(await page.inputValue('#phone')).toBe('139 1234 5678')
      expect(downloads).toStrictEqual([url])
      expect(await failures()).toStrictEqual([])
    } finally {
      await close()
    }
  })
}

for (const [name, fields, selector, first, carried, next, original] of [
  ['phone', phone, '#phone', '13912345678', '13912345678', '13712345678', '138 0000 0000'],
  ['pin', pin, '#pin-0', '8', '8234', '9999', '1'],
]) {
  it(`${name} 编辑器被改过之后，提交的仍是最后一次 $set 的值`, async () => {
    const { page, writes, close, failures } = await openForm(fields, '', widgets)
    try {
      await page.fill(selector, first)
      expect(await page.inputValue(`#${name}-value`)).toBe(carried)
      await page.evaluate(([field, value]) => window.$kxed.fields.set(field, value), [name, next])
      await save(page, writes, `field:${name}`, next)
      expect(await failures()).toStrictEqual([])
    } finally {
      await close()
    }
  })

  for (const edits of [[], [original], [original, first]]) {
    it(`$set 之后再编辑 ${edits.length} 次时，${name} 在 widgets 恢复后提交最后一次写入`, async () => {
      const { page, writes, close, failures } = await openForm(fields)
      try {
        const initial = await page.inputValue(`#${name}-value`)
        await page.fill(selector, first)
        await page.evaluate(([field, value]) => window.$kxed.fields.set(field, value), [name, next])
        for (const value of edits) await page.fill(selector, value)
        expect(await page.inputValue(`#${name}-value`)).toBe(next)
        await page.getByRole('button', { name: '保存' }).click()
        await page.locator(`script[data-kxed-asset="${key}"][data-kxed-ready]`).waitFor({ state: 'attached' })
        await page.getByRole('alertdialog').getByRole('button').click()
        expect(writes).toStrictEqual([])
        await save(page, writes, `field:${name}`, [next, initial, carried][edits.length])
        expect(await failures()).toStrictEqual([])
      } finally {
        await close()
      }
    })
  }
}

it('普通 hidden 输入与另一个表单里的掩码字段不推迟提交，也不加载 widgets', async () => {
  const fields = `<input type="hidden" name="version" value="1" data-livecell-bind="field:version">
    <input type="hidden" data-kxed-carrier data-livecell-bind="field:range" value="">
    <input id="title" type="text" data-livecell-bind="field:title">`
  const { page, writes, downloads, close, failures } = await openForm(fields, `<form>${phone}</form>`)
  try {
    await page.fill('#title', 'Updated')
    await save(page, writes, 'field:title', 'Updated')
    expect(await page.getByRole('alertdialog').count()).toBe(0)
    expect(downloads).toStrictEqual([])
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

const assignedRange = '2026-05-01/2026-05-31'

it('$set 之后失焦时迟到的 change 不覆盖已赋的范围', async () => {
  const { page, writes, close, failures } = await openForm(range, '', widgets, components)
  try {
    await page.fill('#start', '2026-04-04')
    expect(await page.inputValue('#stay-value')).toBe('2026-04-04/2026-04-30')
    await page.evaluate((value) => window.$kxed.fields.set('stay', value), assignedRange)
    await save(page, writes, 'field:stay', assignedRange)
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('聚焦时下载失败，保存时重试下载，可用的结束日期仍可编辑', async () => {
  const { page, writes, close, failures } = await openForm(range.replace('id="start"', 'id="start" disabled'), '', widgets, '')
  try {
    const focusRetry = page.waitForResponse(`**${componentUrl}`)
    await page.fill('#end', '2026-04-24')
    await (await focusRetry).finished()
    await page.waitForFunction((key) => document.querySelectorAll(`script[data-kxed-asset="${key}"]`).length === 1, componentKey)
    expect(await page.inputValue('#stay-value')).toBe('2026-04-01/2026-04-30')
    await page.route(`**${componentUrl}`, (route) => route.fulfill({ contentType: 'text/javascript', body: components }))
    await page.getByRole('button', { name: '保存' }).click()
    await page.locator(`script[data-kxed-asset="${componentKey}"][data-kxed-ready]`).waitFor({ state: 'attached' })
    await page.getByRole('alertdialog').getByRole('button').click()
    expect(writes).toStrictEqual([])
    await page.fill('#end', '2026-04-18')
    await save(page, writes, 'field:stay', '2026-04-01/2026-04-18')
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

for (const [name, set, edit, expected] of [
  ['两个日期都改过', false, '2026-04-27', '2026-04-04/2026-04-27'],
  ['最后一步是 $set', true, null, assignedRange],
  ['$set 之后把日期改回原值', true, '2026-04-01', '2026-04-01/2026-04-30'],
] satisfies [string, boolean, string | null, string][]) {
  it(`组件脚本不可用时范围字段拦下保存，恢复后按操作结果提交：${name}`, async () => {
    const { page, writes, close, failures } = await openForm(range, '', widgets, '')
    const retry = Promise.withResolvers<void>()
    let downloads = 0
    try {
      await page.route(`**${componentUrl}`, async (route) => {
        downloads++
        await retry.promise
        return route.fulfill({ contentType: 'text/javascript', body: components })
      })
      const focused = page.waitForRequest(`**${componentUrl}`)
      await page.fill('#start', '2026-04-04')
      await focused
      if (set) await page.evaluate((value) => window.$kxed.fields.set('stay', value), assignedRange)
      if (edit) await page.fill(set ? '#start' : '#end', edit)
      expect(await page.inputValue('#stay-value')).toBe(set ? assignedRange : '2026-04-01/2026-04-30')
      await page.getByRole('button', { name: '保存' }).click()
      const dialog = page.getByRole('alertdialog')
      expect(await dialog.innerText()).toMatch(/try again/i)
      expect(writes).toStrictEqual([])
      retry.resolve()
      await page.locator(`script[data-kxed-asset="${componentKey}"][data-kxed-ready]`).waitFor({ state: 'attached' })
      await dialog.getByRole('button').click()
      await save(page, writes, 'field:stay', expected)
      expect(await page.inputValue('#stay-value')).toBe(expected)
      expect(downloads).toBe(1)
      expect(await failures()).toStrictEqual([])
    } finally {
      retry.resolve()
      await close()
    }
  })
}
