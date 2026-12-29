import { readFileSync } from 'node:fs'
import { WEB } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

const CASES = JSON.parse(readFileSync(WEB + 'tests/fixtures/condition-cases.json', 'utf8'))

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const when = (condition) => `x-data="{}" data-kxed-when="${JSON.stringify(condition).replaceAll('&', '&amp;').replaceAll('"', '&quot;')}" x-show="$when"`
const root = (body) => `<main id="lc-p" data-livecell-page="p" data-livecell-revision="1">${body}</main>`

// 一页放下全部样例：每条的字段各放在自己的前缀下。
function scoped([op, target, ...rest], prefix) {
  if (op === 'and' || op === 'or') return [op, target.map((node) => scoped(node, prefix))]
  if (op === 'not') return [op, scoped(target, prefix)]
  return [op, `${prefix}.${target}`, ...rest]
}

it('每个共享样例都按页面自带的 store 显示或隐藏对应元素', async () => {
  const store = Object.fromEntries(CASES.map(({ state }, at) => [`c${at}`, state]))
  const body = CASES.map(({ condition }, at) => `<p id="case-${at}" ${when(scoped(condition, `c${at}`))}>${at}</p>`).join('')
  const opened = await openPage(browser, root(`${body}<script type="application/json" data-livecell-store>${JSON.stringify(store)}</script><p id="last" x-data="{ready:true}" x-text="ready"></p>`))
  try {
    await opened.page.waitForFunction(() => document.getElementById('last').textContent === 'true')
    const shown = await opened.page.evaluate((count) => Array.from({ length: count }, (_, at) => document.getElementById(`case-${at}`).checkVisibility()), CASES.length)
    expect(CASES.map(({ name }, at) => [name, shown[at]])).toStrictEqual(CASES.map(({ name, holds }) => [name, holds]))
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('服务端补丁只改条件时，字段不变元素也跟着更新', async () => {
  // 区域里另有一个字段：局部更新只通知区域内字段的读者，条件读的 kind 在区域外。
  const region = (note) => `<section data-livecell-key="r">${note}<input data-livecell-bind="field:other" value=""></section>`
  const note = (attrs) => `<p id="note" ${attrs}>Note</p>`
  const opened = await openPage(browser, root(`<input data-livecell-bind="field:kind" value="business">${region(note(when(['eq', 'kind', 'business'])))}`))
  const { page } = opened
  let seq = 0
  const patch = async (html) => {
    const applied = await page.evaluate(([base_seq, next]) => window.kxedHooks.patchFrame('p', document.getElementById('lc-p'), { base_seq, next_seq: base_seq + 1, templates: [], ops: [{ RegionPatch: { target: 'key:r', html: next } }] }), [seq, html])
    expect(applied).toBe(true)
    seq += 1
  }
  try {
    await expectReached(page, '#note', true)
    await patch(region(note(when(['eq', 'kind', 'personal']))))
    await expectReached(page, '#note', false)
    await patch(region(note(when(['not', ['eq', 'kind', 'personal']]))))
    await expectReached(page, '#note', true)
    await patch(region(note(when(['eq', 'kind', 'personal']))))
    await expectReached(page, '#note', false)
    await patch(region(note('')))
    await expectReached(page, '#note', true)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
