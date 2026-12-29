import type { Browser, Page } from 'playwright-core'
import type { WireEffect } from '#runtime/protocol/index'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>) {
  const effects = await bundle('tests/support/effects-entry.ts')
  const opened = await openPage(browser, body, {
    application: '<script defer src="/effects.js"></script>',
    files: { '/effects.js': { type: 'text/javascript', body: effects } },
  })
  try {
    await opened.page.waitForFunction(() => typeof window.kxedApplyEffects === 'function')
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const apply = (page: Page, effects: WireEffect[]) => page.evaluate((list) => window.kxedApplyEffects(list), effects)
const keys = (page: Page, name: string) => page.evaluate((stream) => Array.from(window.element(`[data-kxed-stream="${stream}"]`).children, (item) => `${item.getAttribute('data-kxed-stream-key')}:${item.textContent}`), name)
const insert = (key: string, text: string, at: Extract<WireEffect, { kind: 'stream_insert' }>['at'] = 'end', limit?: number): WireEffect => ({ kind: 'stream_insert', name: 'messages', key, html: `<li>${text}</li>`, at, ...(limit === undefined ? {} : { limit }) })

it('流式插入按位置放置、原地替换、超限时从另一端裁掉，并按 key 删除', async () => {
  await within('<ul data-kxed-stream="messages"></ul>', async (page) => {
    await apply(page, [insert('a', 'A'), insert('b', 'B'), insert('c', 'C')])
    expect(await keys(page, 'messages')).toStrictEqual(['a:A', 'b:B', 'c:C'])

    await apply(page, [insert('b', 'B2', 'start')])
    expect(await keys(page, 'messages'), '已有的 key 在原位置替换').toStrictEqual(['a:A', 'b:B2', 'c:C'])

    await apply(page, [insert('z', 'Z', 'start', 2)])
    expect(await keys(page, 'messages'), '从开头插入时裁掉末尾').toStrictEqual(['z:Z', 'a:A'])

    await apply(page, [insert('y', 'Y', 'end', 2)])
    expect(await keys(page, 'messages'), '从末尾插入时裁掉开头').toStrictEqual(['a:A', 'y:Y'])

    await apply(page, [
      { kind: 'stream_delete', name: 'messages', key: 'a' },
      { kind: 'stream_delete', name: 'absent', key: 'y' },
    ])
    expect(await keys(page, 'messages')).toStrictEqual(['y:Y'])
  })
})

it('页面 morph 保留流式条目，并按 key 合并已渲染的条目、不重复', async () => {
  const region = (items: string) => `<section id="lc-page" data-livecell-id="page"><h1>Chat</h1><ul data-kxed-stream="messages">${items}</ul></section>`
  await within(region('<li data-kxed-stream-key="seed">Seed</li>'), async (page) => {
    await apply(page, [insert('live', 'Live')])
    const rendered = region('<li data-kxed-stream-key="seed">Seed v2</li>')
    await apply(page, [{ kind: 'morph', target: 'page', html: rendered }])
    expect(await keys(page, 'messages')).toStrictEqual(['seed:Seed v2', 'live:Live'])

    await apply(page, [{ kind: 'morph', target: 'page', html: rendered }, insert('next', 'Next')])
    expect(await keys(page, 'messages'), 'morph 之后的插入在合并后的列表上只落一次').toStrictEqual(['seed:Seed v2', 'live:Live', 'next:Next'])
  })
})

it('append_html 帧按顺序追加，随后的回执 morph 替换掉它们', async () => {
  const region = (lines: string) => `<section id="lc-page" data-livecell-id="page"><ol id="lc-log" data-livecell-id="log">${lines}</ol></section>`
  const lines = (page: Page) => page.evaluate(() => Array.from(document.querySelectorAll('#lc-log li'), (line) => line.textContent))
  const append = (text: string): WireEffect => ({ kind: 'append', target: 'log', html: `<li>${text}</li>` })
  await within(region('<li>start</li>'), async (page) => {
    for (const token of ['a', 'b', 'c']) await apply(page, [append(token)])
    expect(await lines(page)).toStrictEqual(['start', 'a', 'b', 'c'])

    await apply(page, [append('d'), { kind: 'morph', target: 'page', html: region('<li>start</li><li>abcd</li>') }])
    expect(await lines(page), '回执带的片段先于它的页面 morph 落地').toStrictEqual(['start', 'abcd'])
  })
})

it('某条 append 或流条目有问题时上报错误，响应的其余部分照常应用', async () => {
  const body = '<ol id="lc-log" data-livecell-id="log"></ol><ul data-kxed-stream="messages"></ul>'
  await within(body, async (page) => {
    const outcome = await page.evaluate(async () => {
      const errors: string[] = []
      window.addEventListener('livecell:error', (event) => errors.push((event as CustomEvent<{ message: string }>).detail.message))
      const events: string[] = []
      window.addEventListener('after-broken', () => events.push('after-broken'))
      await window.kxedApplyEffects([
        { kind: 'append', target: 'absent', html: '<p>x</p>' },
        { kind: 'stream_insert', name: 'messages', key: 'bad', html: 'no element', at: 'end' },
        { kind: 'append', target: 'log', html: '<li>kept</li>' },
        { kind: 'stream_insert', name: 'messages', key: 'good', html: '<li>good</li>', at: 'end' },
        { kind: 'event', name: 'after-broken', payload: {} },
      ])
      return {
        errors,
        events,
        log: Array.from(document.querySelectorAll('#lc-log li'), (line) => line.textContent),
        messages: Array.from(document.querySelectorAll('[data-kxed-stream] > *'), (item) => item.getAttribute('data-kxed-stream-key')),
      }
    })
    expect(outcome).toStrictEqual({
      errors: ['Missing append target absent', 'Stream item bad has no element'],
      events: ['after-broken'],
      log: ['kept'],
      messages: ['good'],
    })
  })
})
