import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

async function within(content, run) {
  const root = `<div data-livecell-page="p0" data-livecell-endpoint="/events" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-push="none" data-livecell-revision="0">
    <main id="lc-p0" data-livecell-id="p0">${content}</main></div>`
  const capabilities = { protocol: 1, transport: ['get', 'post'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }
  const opened = await openPage(browser, root, { files: { '/events': { type: 'application/json', body: JSON.stringify(capabilities) } } })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('切页替换搜索框后，按字段路径恢复焦点并将选区收至新值长度', async () => {
  const input = '<input type="search" data-livecell-model="field:users.search" value="中文🚀abc">'
  await within(input, async (page) => {
    const cases = await page.evaluate(async () => {
      const results = []
      let page = 0
      let next = ''
      window.fetch = async (_, init) => {
        const request = JSON.parse(init.body)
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
          const before = document.querySelector('[type=search]')
          before.value = '中文🚀abc'
          before.focus()
          before.setSelectionRange(start, end)
          next = value
          await window.$kxed.navigate('/p' + (page + 1))
          const after = document.querySelector('[type=search]')
          results.push({ value, start, end, replaced: !before.isConnected, focused: after === document.activeElement, actual: [after.value, after.selectionStart, after.selectionEnd] })
        }
      }
      return results
    })
    for (const { value, start, end, replaced, focused, actual } of cases) {
      assert.ok(replaced && focused, JSON.stringify({ value, start, end, replaced, focused }))
      assert.deepEqual(actual, [value, Math.min(start, value.length), Math.min(end, value.length)])
    }
  })
})

test('不同表单中的同名单选组各自保留草稿，局部重绘和重置都不会串组', async () => {
  await within('<div id="forms"></div>', async (page) => {
    const cases = await page.evaluate(() => {
      const host = document.getElementById('forms')
      const render = (values, label) => {
        const options = values.map((n) => `<label data-livecell-key="row:${n}"><input type="radio" name="level" data-livecell-bind="field:level" value="${n}" ${n === 0 ? 'checked' : ''}></label>`).join('')
        const form = (id) => `<form id="${id}"><div data-livecell-field="level">${options}</div><button type="button">${label}</button></form>`
        return form('a') + form('b')
      }
      const results = []
      for (let count = 2; count <= 5; count++) {
        const values = Array.from({ length: count }, (_, i) => i)
        host.innerHTML = render(values, 'old')
        const pick = (name, n) => host.querySelector(`#${name} [value="${n}"]`).click()
        const read = () => [...host.querySelectorAll('form')].map((form) => [...form.querySelectorAll('input:checked')].map((el) => Number(el.value)))
        for (let i = 1; i < count; i++) {
          pick('a', i)
          pick('b', count - i)
          host.querySelector('button').focus()
          window.Kxed.patchDomTree(host, `<div id="forms">${render(values.toReversed(), 'new')}</div>`)
          const current = read()
          host.querySelector('#a').reset()
          const reset = read()
          host.querySelector('#b').reset()
          results.push({ count, i, current, reset, label: host.querySelector('button').textContent })
        }
      }
      return results
    })
    for (const { count, i, current, reset, label } of cases) {
      assert.equal(label, 'new')
      assert.deepEqual(current, [[i], [count - i]], JSON.stringify({ count, i }))
      assert.deepEqual(reset, [[0], [count - i]], JSON.stringify({ count, i }))
    }
  })
})

test('排队或等待回执期间再次输入，只有最新版本的回执能解除草稿保护', async () => {
  await within('<form id="edit"><textarea data-livecell-bind="field:body"></textarea></form>', async (page) => {
    const results = await page.evaluate(async () => {
      const responses = []
      let revision = 0
      window.fetch = async (_, init) => {
        const request = JSON.parse(init.body)
        return new Promise((resolve) => {
          responses.push(() => resolve(Response.json({ version: 1, page: 'p0', revision: ++revision, event_id: request.event_id, assets: [], effects: [] })))
        })
      }
      const type = (value) => {
        const el = document.querySelector('textarea')
        el.value = value
        el.dispatchEvent(new Event('input', { bubbles: true }))
      }
      const morph = () => {
        const form = document.getElementById('edit')
        window.Kxed.patchDomTree(form, '<form id="edit"><textarea data-livecell-bind="field:body">server</textarea></form>')
        return form.querySelector('textarea').value
      }
      const send = (value) => window.$kxed.request.update('field:body', value, { transport: 'post' })
      const settle = async (promise) => {
        responses.shift()()
        await promise
      }
      const results = []
      for (const queued of [true, false]) {
        for (const edits of [['new'], ['中', '中文🚀'], ['other', 'old'], ['']]) {
          type('old')
          const blocker = queued && window.$kxed.request.update('field:title', 'queued', { transport: 'post' })
          const stale = send('old')
          for (const value of edits) type(value)
          if (blocker) await settle(blocker)
          await settle(stale)
          const kept = morph()
          await settle(send(edits.at(-1)))
          results.push({ queued, edits, kept, confirmed: morph() })
        }
      }
      return results
    })
    for (const item of results) {
      assert.equal(item.kept, item.edits.at(-1), JSON.stringify(item))
      assert.equal(item.confirmed, 'server', JSON.stringify(item))
    }
  })
})
