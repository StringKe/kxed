import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'
import { defined } from '#tests/defined'
import type { Browser, Page } from 'playwright-core'

type ProbeWindow = typeof window & { __focusLog: unknown[] }

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const entry = await bundle('tests/support/local-first-entry.ts')
  const opened = await openPage(browser, body, { runtime: false, application: '<script defer src="/local.js"></script>', files: { '/local.js': { type: 'text/javascript', body: entry } } })
  try {
    await opened.page.waitForFunction(() => window.kxedLocal !== undefined)
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const rules = (list: object[]) => JSON.stringify(list).replaceAll("'", '&#39;')
const required = (message: string) => ({ rule: 'required', message })

const form = (extra = '') => `
  <form>
    <div data-livecell-field id="name-field">
      <input id="name" type="text" data-livecell-bind="field:name" aria-describedby="hint" data-livecell-rules='${rules([required('Name required'), { rule: 'min_length', value: 3, message: 'Too short' }])}'>
      <p id="name-error" data-livecell-error-for="name" hidden></p>
    </div>
    <div data-livecell-field id="role-field">
      <input id="role" type="hidden" data-livecell-bind="field:role" value="" data-livecell-rules='${rules([required('Role required')])}'>
      <button id="trigger" type="button" data-livecell-invalid-for="role">pick</button>
      <button id="admin" type="button" data-livecell-click="$field.select" data-livecell-params='["role","admin"]'>admin</button>
      <p id="role-error" data-livecell-error-for="role" hidden></p>
    </div>
    <div data-livecell-field id="later-field" style="display:none">
      <input id="later" type="text" data-livecell-bind="field:later" data-livecell-rules='${rules([required('Later required')])}'>
      <p id="later-error" data-livecell-error-for="later" hidden></p>
    </div>
    ${extra}
    <button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button>
  </form>`

const error = (page: Page, id: string) =>
  page.evaluate((name) => {
    const element = window.element(`#${name}-error`)
    const target = window.element(`#${name}`)
    return { text: element.textContent, hidden: element.hidden, client: element.dataset.livecellClientError ?? null, invalid: target.getAttribute('aria-invalid'), field: window.defined(target.closest<HTMLElement>('[data-livecell-field]')).dataset.livecellInvalid ?? null }
  }, id)

const calls = (page: Page) => page.evaluate(() => window.kxedLocal.calls.map((call) => call.target))

it('字段失去焦点时无论改没改过都校验，值一通过就清除错误', async () => {
  await within(form(), async (page) => {
    expect((await error(page, 'name')).hidden, '没访问过的字段不提示').toBe(true)
    await page.focus('#name')
    await page.locator('#name').blur()
    expect((await error(page, 'name')).text, '用 Tab 跳过空的必填字段也要报错').toBe('Name required')
    for (const value of ['a', 'ab']) {
      await page.fill('#name', value)
      expect(await error(page, 'name'), '已显示的错误随输入重新判定').toStrictEqual({ text: 'Too short', hidden: false, client: 'true', invalid: 'true', field: 'true' })
    }
    expect(await page.getAttribute('#name', 'aria-describedby')).toBe('hint name-error')
    await page.fill('#name', 'abc')
    expect(await error(page, 'name')).toStrictEqual({ text: '', hidden: true, client: null, invalid: null, field: null })
    expect(await page.getAttribute('#name', 'aria-describedby')).toBe('hint')
  })
})

it('用鼠标离开空的必填字段时，下方控件的点击不丢失', async () => {
  const below = '<button id="below" type="button" style="display:block;height:12px;padding:0">below</button>'
  await within(form(below), async (page) => {
    await page.evaluate(() => window.element('#below').addEventListener('click', (event) => ((event.currentTarget as HTMLElement).dataset.clicked = '1')))
    await page.focus('#name')
    const box = defined(await page.locator('#below').boundingBox(), '下方按钮的盒子')
    await page.mouse.move(box.x + 5, box.y + 6)
    await page.mouse.down()
    expect(await page.evaluate(() => document.activeElement?.id), '按下时焦点已经移走').toBe('below')
    expect((await error(page, 'name')).hidden, '鼠标按住期间版面不移动').toBe(true)
    await page.mouse.up()
    await page.waitForFunction(() => window.element('#name-error').textContent === 'Name required')
    expect(await page.getAttribute('#below', 'data-clicked')).toBe('1')
  })
})

it('带校验的动作遇到错误时不发送，显示所有可见字段的错误并聚焦第一个字段', async () => {
  await within(form(), async (page) => {
    await page.click('#save')
    expect(await calls(page)).toStrictEqual([])
    await page.getByRole('log').getByText('2 fields need attention', { exact: true }).waitFor()
    expect((await error(page, 'name')).text).toBe('Name required')
    expect((await error(page, 'role')).text).toBe('Role required')
    expect(await page.evaluate(() => window.element('#later-error').hidden), '没有显示的字段跳过校验').toBe(true)
    expect(await page.evaluate(() => window.defined(document.activeElement).id)).toBe('name')
    expect(await page.getAttribute('#trigger', 'aria-invalid')).toBe('true')

    await page.fill('#name', 'Ada')
    await page.click('#admin')
    expect((await error(page, 'role')).hidden, '乐观选中的值立刻通过规则').toBe(true)
    expect(await page.getAttribute('#trigger', 'aria-invalid')).toBe(null)
    await page.click('#save')
    expect(await calls(page)).toStrictEqual(['$field.select', 'save'])
  })
})

it('服务端渲染的错误不被客户端覆盖或清除', async () => {
  const taken = `<div data-livecell-field><input id="mail" type="text" data-livecell-bind="field:mail" value="nope" data-livecell-rules='${rules([{ rule: 'email', message: 'Not an email' }])}'><p id="mail-error" data-livecell-error-for="mail">Already taken</p></div>`
  await within(form(taken), async (page) => {
    await page.fill('#name', 'Ada')
    await page.click('#admin')
    await page.click('#save')
    expect(await calls(page), '客户端规则仍然拦住发送').toStrictEqual(['$field.select'])
    expect(await error(page, 'mail')).toStrictEqual({ text: 'Already taken', hidden: false, client: null, invalid: null, field: null })
    await page.fill('#mail', 'ada@example.test')
    expect(await error(page, 'mail'), '承载外观的错误行保留到服务端答复').toStrictEqual({ text: 'Already taken', hidden: false, client: null, invalid: null, field: null })
  })
})

it('morph 重画错误槽后客户端错误仍然显示', async () => {
  await within(form(), async (page) => {
    await page.click('#save')
    await page.evaluate(() => {
      const slot = window.element('#name-error')
      slot.hidden = true
      slot.textContent = ''
      delete slot.dataset.livecellClientError
      window.element('#name').removeAttribute('aria-invalid')
      window.kxedLocal.hooks.emit('morph.updated', {})
    })
    expect((await error(page, 'name')).text).toBe('Name required')
    expect((await error(page, 'name')).invalid).toBe('true')
  })
})

it('隐藏的文本载体在提交与失焦时经可见的编辑格校验', async () => {
  const pin = `<div data-livecell-field id="code-field"><input id="code-cell" type="text" data-kxed-pin-index="0"><input id="code" type="text" hidden data-kxed-carrier data-livecell-model="field:code" data-livecell-rules='${rules([required('Code required')])}'><p id="code-error" data-livecell-error-for="code" hidden></p></div>`
  await within(`<form>${pin}<button id="save" type="button" data-livecell-click="save" data-livecell-validate>save</button></form>`, async (page) => {
    await page.click('#save')
    expect(await calls(page)).toStrictEqual([])
    expect((await error(page, 'code')).text).toBe('Code required')
    expect(await page.evaluate(() => window.defined(document.activeElement).id), '焦点落在可见的编辑格，不是隐藏载体').toBe('code-cell')
    await page.evaluate(() => {
      const carrier = window.element<HTMLInputElement>('#code')
      carrier.value = '123'
      carrier.dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect((await error(page, 'code')).hidden).toBe(true)
    await page.click('#save')
    expect(await calls(page)).toStrictEqual(['save'])
  })
})

it('带校验标记的提交按钮在字段通过前拦住表单提交', async () => {
  const body = `<form data-livecell-submit="save"><div data-livecell-field><input id="name" type="text" data-livecell-bind="field:name" data-livecell-rules='${rules([required('Name required')])}'><p id="name-error" data-livecell-error-for="name" hidden></p></div><button id="go" type="submit" data-livecell-validate>go</button></form>`
  await within(body, async (page) => {
    await page.click('#go')
    expect(await calls(page)).toStrictEqual([])
    expect((await error(page, 'name')).text).toBe('Name required')
    await page.fill('#name', 'Ada')
    await page.click('#go')
    expect(await calls(page)).toStrictEqual(['save'])
  })
})

it('控件约束规则在提交前校验相对步长与日期范围', async () => {
  const stepRules = rules([
    { rule: 'numeric', message: 'Must be a number' },
    { rule: 'min', value: 1, message: 'At least 1' },
    { rule: 'max', value: 10, message: 'At most 10' },
    { rule: 'step', value: { step: 2, base: 1, min: 1, max: 10 }, message: 'Step mismatch' },
  ])
  const dateRules = rules([
    { rule: 'date_min', value: '2025-03-01', message: 'Before min' },
    { rule: 'date_max', value: '2025-03-31', message: 'After max' },
    { rule: 'disabled_dates', value: ['2025-03-15'], message: 'Date disabled' },
  ])
  const body = `<form data-livecell-submit="save"><div data-livecell-field><input id="level" type="text" data-livecell-bind="field:level" data-livecell-rules='${stepRules}'><p id="level-error" data-livecell-error-for="level" hidden></p></div><div data-livecell-field><input id="due" type="text" data-livecell-bind="field:due" data-livecell-rules='${dateRules}'><p id="due-error" data-livecell-error-for="due" hidden></p></div><button id="go" type="submit" data-livecell-validate>go</button></form>`
  await within(body, async (page) => {
    const expected = []
    for (let i = 0; i < 24; i++) {
      const level = i % 12
      const day = i < 12 ? 1 : defined([0, 14, 15, 16, 31, 32][i % 6], '日期样例')
      const date = new Date(Date.UTC(2025, 2, day)).toISOString().slice(0, 10)
      await page.fill('#level', String(level))
      await page.fill('#due', date)
      await page.click('#go')
      const levelIssue = level < 1 ? 'At least 1' : level > 10 ? 'At most 10' : level !== 10 && level % 2 === 0 ? 'Step mismatch' : ''
      const dateIssue = day < 1 ? 'Before min' : day > 31 ? 'After max' : day === 15 ? 'Date disabled' : ''
      if (!levelIssue && !dateIssue) expected.push('save')
      expect(await calls(page), JSON.stringify({ level, date })).toStrictEqual(expected)
      for (const [field, issue] of [
        ['level', levelIssue],
        ['due', dateIssue],
      ] as const) {
        const state = await error(page, field)
        expect(state.hidden, JSON.stringify({ level, date, field })).toBe(!issue)
        if (issue) expect(state.text).toBe(issue)
      }
    }
  })
})

it('morph 时表单 key 变了就更新输入框的值，key 不变时保留焦点', async () => {
  const initial = `<div id="lc-page" data-livecell-id="page"><form data-livecell-key="resource-form-0" data-livecell-submit="save"><input id="title" type="text" data-livecell-bind="field:title" value="INIT"></form></div>`
  const normalized = `<div id="lc-page" data-livecell-id="page"><form data-livecell-key="resource-form-1" data-livecell-submit="save"><input id="title" type="text" data-livecell-bind="field:title" value="TRIMMED LIVE"></form></div>`
  const steady = `<div id="lc-page" data-livecell-id="page"><form data-livecell-key="resource-form-1" data-livecell-submit="save"><input id="title" type="text" data-livecell-bind="field:title" value="STEADY"></form></div>`
  const effects = await bundle('tests/support/effects-entry.ts')
  const opened = await openPage(browser, initial, {
    application: '<script defer src="/effects.js"></script>',
    files: { '/effects.js': { type: 'text/javascript', body: effects } },
  })
  try {
    await opened.page.waitForFunction(() => typeof window.kxedApplyEffects === 'function')
    await opened.page.fill('#title', '  trimmed live  ')
    expect(await opened.page.inputValue('#title')).toBe('  trimmed live  ')
    await opened.page.evaluate((html) => window.kxedApplyEffects([{ kind: 'morph', target: 'page', html }]), normalized)
    expect(await opened.page.inputValue('#title')).toBe('TRIMMED LIVE')

    await opened.page.focus('#title')
    await opened.page.fill('#title', 'STEADY')
    await opened.page.evaluate((html) => window.kxedApplyEffects([{ kind: 'morph', target: 'page', html }]), steady)
    expect(await opened.page.inputValue('#title')).toBe('STEADY')
    expect(await opened.page.evaluate(() => document.activeElement?.id)).toBe('title')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('客户端校验与服务端 livecell:validation 都平滑滚动到中央，并以 preventScroll 聚焦', async () => {
  await within(form(), async (page) => {
    await page.evaluate(() => {
      const probe = window as ProbeWindow
      probe.__focusLog = []
      const input = window.element('#name')
      const origScroll = input.scrollIntoView.bind(input)
      const origFocus = input.focus.bind(input)
      input.scrollIntoView = (opts) => {
        probe.__focusLog.push(['scroll', opts])
        return origScroll(opts)
      }
      input.focus = (opts) => {
        probe.__focusLog.push(['focus', opts])
        return origFocus(opts)
      }
    })
    // Client-side validation check()
    await page.click('#save')
    expect(await page.evaluate(() => (window as ProbeWindow).__focusLog)).toStrictEqual([
      ['scroll', { block: 'center', behavior: 'smooth' }],
      ['focus', { preventScroll: true }],
    ])

    // Server-side livecell:validation -> focusFirstInvalid()
    await page.evaluate(() => {
      ;(window as ProbeWindow).__focusLog = []
      window.element('#name').blur()
      window.dispatchEvent(new CustomEvent('livecell:validation'))
    })
    await page.waitForFunction(() => (window as ProbeWindow).__focusLog.length === 2)
    expect(await page.evaluate(() => (window as ProbeWindow).__focusLog)).toStrictEqual([
      ['scroll', { block: 'center', behavior: 'smooth' }],
      ['focus', { preventScroll: true }],
    ])
  })
})
