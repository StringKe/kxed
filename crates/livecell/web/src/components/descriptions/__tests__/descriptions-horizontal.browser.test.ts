import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8')).join('\n')
const STYLES = css('tokens', 'tokens-components', 'livecell', 'components', 'surface', 'tables', 'infolist', 'layout', 'descriptions')
const COLS = '--kxed-cols:1;--kxed-cols-md:2'
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const entry = (id: string, label: string, { style = '', cls = '', value = '值' } = {}) => `<div class="kxed-infolist-entry" id="${id}" style="${style}"><dt class="kxed-infolist-entry-label ${cls}">${label}</dt><dd class="kxed-infolist-entry-value">${value}</dd></div>`
const list = (entries: string, { surface = 'plain', style = COLS } = {}) => `<dl class="kxed-infolist kxed-infolist-horizontal kxed-infolist-columns" data-kxed-surface="${surface}" style="${style}">${entries}</dl>`

async function measure(body: string, width = 1200) {
  const opened = await openPage(browser, body, { runtime: false, head: `<style>${STYLES}</style>`, viewport: { width, height: 800 } })
  try {
    const boxes = await opened.page.evaluate(() =>
      Object.fromEntries(
        [...document.querySelectorAll('.kxed-infolist-entry')].map((row) => {
          const box = (el: Element) => (({ left, right, top, width, height }) => ({ left, right, top, width, height }))(el.getBoundingClientRect())
          return [row.id, { ...box(row), label: box(row.children[0]), value: box(row.children[1]), list: box(window.defined(row.parentElement)) }]
        }),
      ),
    )
    expect(await opened.failures()).toStrictEqual([])
    return boxes
  } finally {
    await opened.close()
  }
}
const expectSame = (a: number, b: number, message: string) => expect(Math.abs(a - b) < 0.6, `${message}: ${a} / ${b}`).toBeTruthy()

for (const surface of ['plain', 'card', 'filled']) {
  it(`横排 ${surface}：同列的值左缘对齐，整行、跨两列与隐藏标签的条目值接到行尾`, async () => {
    const got = await measure(
      list(entry('short', '名称') + entry('other', '另一列里明显更长的标签') + entry('long', '同一列里更长的标签') + entry('next', '值') + entry('full', '整行', { style: '--kxed-span-full:1 / -1' }) + entry('two', '跨两列', { style: '--kxed-span-md:2' }) + entry('hidden', '隐藏', { cls: 'kxed-sr-only' }), { surface }),
    )
    expectSame(got.short.value.left, got.long.value.left, '第一列的值')
    expectSame(got.other.value.left, got.next.value.left, '第二列的值')
    for (const id of ['full', 'two']) {
      expect(got[id].width > got[id].list.width - 3, `${id} 占满整行`).toBeTruthy()
      expectSame(got[id].value.left, got.short.value.left, `${id} 的值与第一列对齐`)
      expect(got[id].right - got[id].value.right < 2, `${id} 的值接到行尾`).toBeTruthy()
    }
    expectSame(got.hidden.width, got.short.width, '隐藏标签的条目只占一列')
    expect(got.hidden.value.width > got.hidden.width - 2, '隐藏标签时值占满条目').toBeTruthy()
  })
}

for (const surface of ['card', 'filled']) {
  it(`横排 ${surface}：同排条目更高时标签格仍撑满整行`, async () => {
    const { short, tall } = await measure(list(entry('short', '名称') + entry('tall', '说明', { value: '第一行<br>第二行<br>第三行' }), { surface }))
    expect(tall.value.height > 60, JSON.stringify(tall)).toBeTruthy()
    expectSame(short.height, tall.height, '两格同高')
    expect(short.height - short.label.height < 2, `标签格撑满: ${JSON.stringify(short)}`).toBeTruthy()
  })
}

it('横排图片条目的标签与图片顶部对齐，文本条目仍按基线对齐', async () => {
  const image = `<a href="/x"><img class="kxed-infolist-image" alt="Logo" width="160" height="160" src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='160' height='160'/%3E"></a>`
  const got = await measure(list(entry('image', 'Logo', { value: image }) + entry('text', '名称', { value: '<span style="font-size:32px">值</span>' }), { style: '--kxed-cols:1' }))
  expect(Math.abs(got.image.label.top - got.image.value.top) < 4, JSON.stringify(got.image)).toBeTruthy()
  expect(got.text.label.top - got.text.value.top > 6, JSON.stringify(got.text)).toBeTruthy()
})

it('标签列随内容变宽，封顶 12rem', async () => {
  const got = await measure(list(entry('short', '名称'), { style: '--kxed-cols:1' }) + list(entry('long', '很长的标签'.repeat(12)), { style: '--kxed-cols:1' }) + list(entry('word', 'x'.repeat(80)), { style: '--kxed-cols:1' }))
  expect(got.short.label.width < 60, JSON.stringify(got.short)).toBeTruthy()
  // 列距比条目内的间距宽，多出的一半归标签。
  for (const id of ['long', 'word']) expect(got[id].label.width > 180 && got[id].label.width < 200, JSON.stringify(got[id])).toBeTruthy()
})

it('写了标签宽度时各列等宽，百分比按条目的宽度算', async () => {
  for (const { width, expected } of [
    { width: '10rem', expected: () => 160 },
    { width: '30%', expected: (row: { width: number }) => row.width * 0.3 },
  ]) {
    const got = await measure(list(entry('a', '名称') + entry('b', '另一列里明显更长的标签'), { style: `${COLS};--kxed-infolist-label-width:${width}` }))
    expectSame(got.a.width, got.b.width, `${width} 时两列等宽`)
    for (const row of [got.a, got.b]) expectSame(row.label.width, expected(row), `标签宽 ${width}`)
  }
})

it('窄屏上横排条目各占一行，值不缩成一条窄列', async () => {
  const got = await measure(list(entry('a', '名称') + entry('b', '跨两列', { style: '--kxed-span:2' }), { style: '--kxed-cols:2' }), 390)
  for (const row of [got.a, got.b]) {
    expectSame(row.width, row.list.width, '条目占满一行')
    expect(row.value.width > 250, JSON.stringify(row)).toBeTruthy()
  }
})
