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

function open(body: string, ...names: string[]) {
  return openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css"><style>:root { --kxed-placeholder: rgb(1, 2, 3) }</style>',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', ...names) } },
  })
}

it('没有组件样式时，表格、标题段落、占位文字与带 kxed- 类的列表按钮由基础层归一', async () => {
  const body = '<table></table><h1>a</h1><h2>a</h2><h3>a</h3><h4>a</h4><h5>a</h5><h6>a</h6><p>a</p><dl><dd>a</dd></dl><figure>a</figure><ul class="kxed-x"><li>a</li></ul><ol class="kxed-x"><li>a</li></ol><button class="kxed-x">a</button><input placeholder="a"><textarea placeholder="a"></textarea>'
  const opened = await open(body)
  try {
    const got = await opened.page.evaluate(() => {
      const read = (selector: string, names: string[], pseudo?: string) => Array.from(document.querySelectorAll(selector), (node) => names.map((name) => getComputedStyle(node, pseudo).getPropertyValue(name)).join(' | '))
      return {
        adjust: read('html', ['text-size-adjust']),
        table: read('table', ['border-collapse']),
        blocks: read('h1, h2, h3, h4, h5, h6, p, dl, dd, figure', ['margin']),
        lists: read('.kxed-x:is(ul, ol)', ['margin', 'padding', 'list-style-type']),
        button: read('button', ['border-top-width', 'background-color']),
        placeholders: read('input, textarea', ['color', 'opacity'], '::placeholder'),
      }
    })
    expect(got).toStrictEqual({
      adjust: ['100%'],
      table: ['collapse'],
      blocks: Array(10).fill('0px'),
      lists: Array(2).fill('0px | 0px | none'),
      button: ['0px | rgba(0, 0, 0, 0)'],
      placeholders: Array(2).fill('rgb(1, 2, 3) | 1'),
    })
  } finally {
    await opened.close()
  }
})

it('不带 kxed- 类的列表与按钮保持浏览器默认外观', async () => {
  const opened = await open('<ul class="own"><li>a</li></ul><ol><li>a</li></ol><button class="own">a</button>')
  try {
    const got = await opened.page.evaluate(() => {
      const button = getComputedStyle(window.element('button'))
      return {
        lists: Array.from(document.querySelectorAll('ul, ol'), (node) => `${getComputedStyle(node).listStyleType} ${getComputedStyle(node).paddingLeft} ${getComputedStyle(node).marginTop}`),
        border: `${button.borderTopWidth} ${button.borderTopStyle}`,
        background: button.backgroundColor,
      }
    })
    expect(got.lists).toStrictEqual(['disc 40px 16px', 'decimal 40px 16px'])
    expect(got.border).toBe('2px outset')
    expect(got.background).not.toBe('rgba(0, 0, 0, 0)')
  } finally {
    await opened.close()
  }
})

it('基础层归零后，自定义内容的菜单键仍无边框底色，表格空态说明与详情里的 HTML 标题仍留间距，选项搜索框的占位文字不随字段出错变色', async () => {
  const body = `<button class="kxed-menu-trigger kxed-color-primary">a</button>
    <table><tbody><tr><td class="kxed-table-empty"><p class="kxed-table-description">a</p></td></tr><tr><td class="kxed-table-forbidden"><p class="kxed-label">a</p></td></tr></tbody></table>
    <dl><dd class="kxed-infolist-entry-value"><h1>a</h1></dd></dl>
    <div class="kxed-field"><input class="kxed-options-search" placeholder="a"><p class="kxed-error">a</p></div>`
  const opened = await open(body, 'input.css', 'field-shell.css', 'buttons.css', 'tables.css', 'infolist.css', 'button-variants.css', 'menu.css')
  try {
    const got = await opened.page.evaluate(() => {
      const style = (selector: string, pseudo?: string) => getComputedStyle(window.element(selector), pseudo)
      const trigger = style('.kxed-menu-trigger')
      return {
        trigger: `${trigger.borderTopWidth} ${trigger.backgroundColor}`,
        gaps: ['.kxed-table-description', '.kxed-label', 'h1'].map((selector) => parseFloat(style(selector).marginTop) > 0),
        search: style('.kxed-options-search', '::placeholder').color,
      }
    })
    expect(got).toStrictEqual({ trigger: '0px rgba(0, 0, 0, 0)', gaps: [true, true, true], search: 'rgb(1, 2, 3)' })
  } finally {
    await opened.close()
  }
})

it('图标菜单键按自己的变体取色，与同变体的普通图标键一致', async () => {
  const variants = ['subtle', 'default', 'filled']
  const body = variants.map((variant) => ['', ' kxed-menu-trigger'].map((extra) => `<button class="kxed-action-icon kxed-color-primary kxed-button-${variant}${extra}">a</button>`).join('')).join('')
  const opened = await open(body, 'buttons.css', 'button-variants.css', 'menu.css')
  try {
    const got = await opened.page.evaluate(() =>
      Array.from(document.querySelectorAll('button'), (node) => {
        const { color, backgroundColor, borderTopWidth, borderTopColor } = getComputedStyle(node)
        return [color, backgroundColor, borderTopWidth, borderTopColor].join(' | ')
      }),
    )
    expect(got.filter((_, index) => index % 2 === 1)).toStrictEqual(got.filter((_, index) => index % 2 === 0))
    expect(new Set(got).size).toBe(variants.length)
  } finally {
    await opened.close()
  }
})

it('布局容器作为网格子项时不被放宽内容撑开', async () => {
  const wide = '<div><div style="overflow: auto"><div style="width: 600px; height: 1px"></div></div></div>'
  const names = ['kxed-stack', 'kxed-group', 'kxed-section-body', 'kxed-fieldset-body', 'kxed-wizard', 'kxed-wizard-panel', 'kxed-dashboard-with-filters']
  const cells = [
    ['kxed-grid', 'kxed-page-grid-item'],
    ['kxed-widgets', 'kxed-widget'],
  ]
  const body = [...names.map((name) => `<div style="display: grid; width: 200px"><div class="${name}" data-probe>${wide}</div></div>`), ...cells.map(([grid, cell]) => `<div style="display: grid; width: 200px"><div class="${grid}"><div class="${cell}" data-probe>${wide}</div></div></div>`)].join('')
  const opened = await open(body, 'layouts.css', 'layout.css', 'widget.css')
  try {
    const widths = await opened.page.evaluate(() => Array.from(document.querySelectorAll('[data-probe]'), (node) => `${node.parentElement?.className ?? ''} ${node.className} ${node.getBoundingClientRect().width}`))
    expect(widths.filter((line) => Number(line.split(' ').at(-1)) > 200)).toStrictEqual([])
    expect(widths).toHaveLength(names.length + cells.length)
  } finally {
    await opened.close()
  }
})
