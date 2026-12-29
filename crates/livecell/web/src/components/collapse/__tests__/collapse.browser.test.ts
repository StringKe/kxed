import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const item = (id: string, body = 'text', disabled = false) => `
  <div class="kxed-collapse-item">
    <details class="kxed-collapse-panel${disabled ? ' kxed-collapse-disabled' : ''}" name="faq">
      <summary id="${id}" class="kxed-collapse-header"${disabled ? ' aria-disabled="true" tabindex="-1"' : ''}><span class="kxed-collapse-title">${id}</span><span class="kxed-collapse-chevron" aria-hidden="true"><svg></svg></span></summary>
      <div class="kxed-collapse-body">${body}</div>
    </details>
  </div>`

const open = (body: string) =>
  openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'collapse.css', 'surface.css') } },
  })

it('方向键、Home 与 End 在同一组的标题之间移动，跳过禁用面板', async () => {
  const nested = `<div class="kxed-collapse" data-kxed-surface="plain">${item('inner')}</div>`
  const opened = await open(`<div class="kxed-collapse" data-kxed-surface="plain">${item('a', nested)}${item('off', 'text', true)}${item('c')}</div>`)
  try {
    await opened.page.focus('#a')
    const visited: string[] = []
    for (const key of ['ArrowDown', 'ArrowDown', 'ArrowUp', 'Home', 'End']) {
      await opened.page.keyboard.press(key)
      visited.push(await opened.page.evaluate(() => window.defined(document.activeElement).id))
    }
    expect(visited).toStrictEqual(['c', 'a', 'c', 'a', 'c'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('附加区宽于初始预留时箭头不与它重叠', async () => {
  const extra = '<div class="kxed-collapse-extra"><button style="width: 90px">Edit</button><button style="width: 90px">Delete</button></div>'
  const opened = await open(`<div class="kxed-collapse" data-kxed-surface="plain">${item('a').replace('class="kxed-collapse-item"', 'class="kxed-collapse-item kxed-collapse-has-extra"').replace('</details>', `</details>${extra}`)}</div>`)
  try {
    await opened.page.waitForFunction(() => window.element('.kxed-collapse-chevron').getBoundingClientRect().right <= window.element('.kxed-collapse-extra').getBoundingClientRect().left)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('默认外观的尺寸、内边距、箭头与禁用透明度是固定值，展开后箭头旋转 180 度', async () => {
  const opened = await open(`<div class="kxed-collapse" data-kxed-surface="plain">${item('a')}${item('off', 'text', true)}</div>`)
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const style = (selector: string) => getComputedStyle(window.element(selector))
        return {
          height: Math.round(window.element('#a').getBoundingClientRect().height),
          padding: [style('#a').paddingLeft, style('.kxed-collapse-body').paddingTop, style('.kxed-collapse-body').paddingBottom],
          chevron: [style('#a .kxed-collapse-chevron').width, style('#a .kxed-collapse-chevron').rotate],
          disabled: style('#off').opacity,
        }
      })
    expect(await read()).toStrictEqual({ height: 49, padding: ['16px', '5px', '16px'], chevron: ['15px', 'none'], disabled: '0.4' })
    await opened.page.click('#a')
    await opened.page.waitForFunction(() => getComputedStyle(window.element('#a .kxed-collapse-chevron')).rotate === '180deg')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
