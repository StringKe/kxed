import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

// 下游 raw_html 里没写任何 class 的元素也走全局基线：盒模型、表单控件字体与大小写。
const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

it('无 class 元素按 border-box 计尺寸，表单控件跟随页面字体', async () => {
  const opened = await openPage(browser, '<div style="font-family: Georgia; font-size: 18px"><div id="box" style="width: 200px; padding: 10px; border: 1px solid"></div><button id="btn">Save</button><input id="field"><select id="pick"><option>a</option></select><textarea id="area"></textarea></div>', {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css') } },
  })
  try {
    const got = await opened.page.evaluate(() => {
      const style = (id: string) => getComputedStyle(window.element('#' + id))
      return {
        width: window.element('#box').getBoundingClientRect().width,
        fonts: ['btn', 'field', 'pick', 'area'].map((id) => `${style(id).fontFamily} ${style(id).fontSize}`),
      }
    })
    expect(got.width).toBe(200)
    expect(got.fonts).toStrictEqual(Array(4).fill('Georgia 18px'))
  } finally {
    await opened.close()
  }
})

it('原生勾选框与进度条取所在容器的主色，换在 .kxed-fly 上的主色也生效', async () => {
  const native = '<input type="checkbox" checked><input type="range"><progress max="2" value="1"></progress>'
  const opened = await openPage(browser, `${native}<div class="kxed-fly" style="--kxed-primary: rgb(1, 2, 3)">${native}</div>`, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css"><style>:root { --kxed-primary: rgb(4, 5, 6) }</style>',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css') } },
  })
  try {
    const accents = await opened.page.evaluate(() => Array.from(document.querySelectorAll('input, progress'), (node) => getComputedStyle(node).accentColor))
    expect(accents).toStrictEqual([...Array(3).fill('rgb(4, 5, 6)'), ...Array(3).fill('rgb(1, 2, 3)')])
  } finally {
    await opened.close()
  }
})
