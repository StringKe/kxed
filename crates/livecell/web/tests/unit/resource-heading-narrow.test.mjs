import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'livecell', 'components', 'surface', 'resource']
const body = `<main style="padding:16px"><header class="kxed-resource-page-header"><div class="kxed-resource-page-headings">
  <h1 class="kxed-resource-page-heading">https://example.test/a-very-long-landing-path/that-keeps-going?ref=ABCDEFGH01</h1>
  <div class="kxed-resource-page-status"><span id="badge" style="white-space:nowrap;padding:0 8px">已启用状态</span></div>
  <p class="kxed-resource-page-subheading">副标题</p>
</div></header></main>`
const metaBody = (actions) => `<main style="padding:16px"><header class="kxed-resource-page-header"><div class="kxed-resource-page-headings">
  <h1 class="kxed-resource-page-heading">品牌与外观</h1>
  <p class="kxed-resource-page-subheading">副标题</p>
</div><p class="kxed-resource-page-meta"><span>更新时间 2026-12-23 01:49:26</span><span>更新人 张三</span></p>${actions ? '<div class="kxed-resource-page-actions"><button id="save" style="height:36px;width:72px">保存</button></div>' : ''}</header></main>`
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('长标题把状态徽标挤到边上时，徽标仍完整留在视口内', async () => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 390, height: 800 } })
  try {
    for (const width of [320, 390, 640, 1440]) {
      await opened.page.setViewportSize({ width, height: 800 })
      const state = await opened.page.evaluate(() => {
        const status = document.querySelector('.kxed-resource-page-status').getBoundingClientRect()
        const badge = document.querySelector('#badge').getBoundingClientRect()
        const heading = document.querySelector('h1').getBoundingClientRect()
        return { overflow: document.documentElement.scrollWidth - innerWidth, statusRight: status.right, badgeRight: badge.right, badgeLeft: badge.left, headingRight: heading.right }
      })
      assert.ok(state.overflow <= 0 && state.badgeRight <= state.statusRight + 1 && state.badgeLeft >= state.headingRight, JSON.stringify({ width, state }))
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('页头次要信息宽屏排在最右、动作按钮左边，窄屏折到标题下方', async () => {
  for (const actions of [true, false]) {
    const opened = await openPage(browser, metaBody(actions), { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 1440, height: 800 } })
    try {
      const read = () =>
        opened.page.evaluate(() => {
          const box = (selector) => document.querySelector(selector)?.getBoundingClientRect()
          const meta = document.querySelector('.kxed-resource-page-meta')
          const style = getComputedStyle(meta)
          const probe = document.createElement('i')
          probe.style.color = 'var(--kxed-muted)'
          document.body.append(probe)
          const muted = getComputedStyle(probe).color
          probe.remove()
          return { header: box('.kxed-resource-page-header'), heading: box('h1'), headings: box('.kxed-resource-page-headings'), meta: box('.kxed-resource-page-meta'), save: box('#save'), overflow: document.documentElement.scrollWidth - innerWidth, size: style.fontSize, muted: style.color === muted }
        })
      const wide = await read()
      const dump = JSON.stringify({ actions, wide })
      assert.ok(wide.size === '14px' && wide.muted, `次要信息用弱化的小号文字；${dump}`)
      assert.ok(wide.meta.left >= wide.heading.right && wide.meta.top < wide.heading.bottom && wide.meta.bottom > wide.heading.top, `与标题同一行并在其右侧；${dump}`)
      if (actions) assert.ok(wide.meta.right <= wide.save.left && wide.save.right >= wide.header.right - 1, `排在动作按钮左边；${dump}`)
      else assert.ok(wide.meta.right >= wide.header.right - 1, `没有按钮时贴页头右缘；${dump}`)

      await opened.page.setViewportSize({ width: 390, height: 800 })
      const narrow = await read()
      const narrowDump = JSON.stringify({ actions, narrow })
      assert.ok(narrow.overflow <= 0 && narrow.meta.right <= narrow.header.right + 1, `窄屏不溢出；${narrowDump}`)
      assert.ok(narrow.meta.top >= narrow.headings.bottom && narrow.meta.left <= narrow.header.left + 1, `窄屏折到标题下方并靠左；${narrowDump}`)
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  }
})
