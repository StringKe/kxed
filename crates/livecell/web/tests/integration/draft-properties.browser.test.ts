import type { Browser, Page } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

async function within(content: string, run: (page: Page) => Promise<void>) {
  const root = `<div data-livecell-page="p0" data-livecell-endpoint="/events" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-push="none" data-livecell-revision="0">
    <main id="lc-p0" data-livecell-id="p0">${content}</main></div>`
  const capabilities = { protocol: 1, transport: ['get', 'post'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }
  const opened = await openPage(browser, root, { files: { '/events': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('切页替换搜索框后，按字段路径恢复焦点并将选区收至新值长度', async () => {
  const input = '<input type="search" data-livecell-model="field:users.search" value="中文🚀abc">'
  await within(input, async (page) => {
    const cases = await page.evaluate(async () => {
      const results: { value: string; start: number; end: number; replaced: boolean; focused: boolean; actual: unknown[] }[] = []
      let page = 0
      let next = ''
      window.fetch = async (_, init) => {
        const request: WireMessage = JSON.parse(init?.body as string)
        const id = 'p' + ++page
        const tag = page % 2 ? 'section' : 'main'
        const html = `<${tag} id="lc-${id}" data-livecell-id="${id}"><input data-livecell-model="field:other"><input type="search" data-livecell-model="field:users.search" value="${next}"></${tag}>`
        const effects = [
          { kind: 'morph', target: request.page, html },
          { kind: 'navigate', url: '/' + id },
        ]
        return Response.json({ version: 1, page: id, connection: 'c' + id, csrf: 't' + id, revision: 0, event_id: request.event_id, assets: [], effects })
      }
      for (const value of ['', '短', '中文🚀abc', 'longer search']) {
        for (const [start, end] of [
          [0, 0],
          [1, 4],
          [2, 7],
          [7, 7],
        ]) {
          const before = window.element<HTMLInputElement>('[type=search]')
          before.value = '中文🚀abc'
          before.focus()
          before.setSelectionRange(start, end)
          next = value
          await window.$kxed.navigate('/p' + (page + 1))
          const after = window.element<HTMLInputElement>('[type=search]')
          results.push({ value, start, end, replaced: !before.isConnected, focused: after === document.activeElement, actual: [after.value, after.selectionStart, after.selectionEnd] })
        }
      }
      return results
    })
    for (const { value, start, end, replaced, focused, actual } of cases) {
      expect(replaced && focused, JSON.stringify({ value, start, end, replaced, focused })).toBeTruthy()
      expect(actual).toStrictEqual([value, Math.min(start, value.length), Math.min(end, value.length)])
    }
  })
})

it('不同表单中的同名单选组各自保留草稿，局部重绘和重置都不会串组', async () => {
  await within('<div id="forms"></div>', async (page) => {
    const cases = await page.evaluate(() => {
      const host = window.element('#forms')
      const render = (values: number[], label: string) => {
        const options = values.map((n) => `<label data-livecell-key="row:${n}"><input type="radio" name="level" data-livecell-bind="field:level" value="${n}" ${n === 0 ? 'checked' : ''}></label>`).join('')
        const form = (id: string) => `<form id="${id}"><div data-livecell-field="level">${options}</div><button type="button">${label}</button></form>`
        return form('a') + form('b')
      }
      const results: { count: number; i: number; current: number[][]; reset: number[][]; label: string | null }[] = []
      for (let count = 2; count <= 5; count++) {
        const values = Array.from({ length: count }, (_, i) => i)
        host.innerHTML = render(values, 'old')
        const pick = (name: string, n: number) => window.element(`#${name} [value="${n}"]`, host).click()
        const read = () => [...host.querySelectorAll('form')].map((form) => [...form.querySelectorAll<HTMLInputElement>('input:checked')].map((el) => Number(el.value)))
        for (let i = 1; i < count; i++) {
          pick('a', i)
          pick('b', count - i)
          window.element('button', host).focus()
          window.defined(window.Kxed?.patchDomTree)(host, `<div id="forms">${render(values.toReversed(), 'new')}</div>`)
          const current = read()
          window.element<HTMLFormElement>('#a', host).reset()
          const reset = read()
          window.element<HTMLFormElement>('#b', host).reset()
          results.push({ count, i, current, reset, label: window.element('button', host).textContent })
        }
      }
      return results
    })
    for (const { count, i, current, reset, label } of cases) {
      expect(label).toBe('new')
      expect(current, JSON.stringify({ count, i })).toStrictEqual([[i], [count - i]])
      expect(reset, JSON.stringify({ count, i })).toStrictEqual([[0], [count - i]])
    }
  })
})

it('排队或等待回执期间再次输入，只有最新版本的回执能解除草稿保护', async () => {
  await within('<form id="edit"><textarea data-livecell-bind="field:body"></textarea></form>', async (page) => {
    const results = await page.evaluate(async () => {
      const responses: (() => void)[] = []
      let revision = 0
      window.fetch = async (_, init) => {
        const request: WireMessage = JSON.parse(init?.body as string)
        return new Promise<Response>((resolve) => {
          responses.push(() => resolve(Response.json({ version: 1, page: 'p0', revision: ++revision, event_id: request.event_id, assets: [], effects: [] })))
        })
      }
      const type = (value: string) => {
        const el = window.element<HTMLTextAreaElement>('textarea')
        el.value = value
        el.dispatchEvent(new Event('input', { bubbles: true }))
      }
      const morph = () => {
        const form = window.element('#edit')
        window.defined(window.Kxed?.patchDomTree)(form, '<form id="edit"><textarea data-livecell-bind="field:body">server</textarea></form>')
        return window.element<HTMLTextAreaElement>('textarea', form).value
      }
      const send = (value: string) => window.$kxed.request.update('field:body', value, { transport: 'post' })
      const settle = async (promise: unknown) => {
        window.defined(responses.shift(), '待回应的请求')()
        await promise
      }
      const results: { queued: boolean; edits: string[]; kept: string; confirmed: string }[] = []
      for (const queued of [true, false]) {
        for (const edits of [['new'], ['中', '中文🚀'], ['other', 'old'], ['']]) {
          type('old')
          const blocker = queued && window.$kxed.request.update('field:title', 'queued', { transport: 'post' })
          const stale = send('old')
          for (const value of edits) type(value)
          if (blocker) await settle(blocker)
          await settle(stale)
          const kept = morph()
          await settle(send(window.defined(edits.at(-1))))
          results.push({ queued, edits, kept, confirmed: morph() })
        }
      }
      return results
    })
    for (const item of results) {
      expect(item.kept, JSON.stringify(item)).toBe(item.edits.at(-1))
      expect(item.confirmed, JSON.stringify(item)).toBe('server')
    }
  })
})
