import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const item = (id, body = 'text', disabled = false) => `
  <div class="kxed-collapse-item">
    <details class="kxed-collapse-panel${disabled ? ' kxed-collapse-disabled' : ''}" name="faq">
      <summary id="${id}" class="kxed-collapse-header"${disabled ? ' aria-disabled="true" tabindex="-1"' : ''}><span class="kxed-collapse-title">${id}</span><span class="kxed-collapse-chevron" aria-hidden="true"><svg></svg></span></summary>
      <div class="kxed-collapse-body">${body}</div>
    </details>
  </div>`

const open = (body) =>
  openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'collapse.css', 'surface.css') } },
  })

test('arrow keys, Home and End move between the headers of one group and skip disabled panels', async () => {
  const nested = `<div class="kxed-collapse" data-kxed-surface="plain">${item('inner')}</div>`
  const opened = await open(`<div class="kxed-collapse" data-kxed-surface="plain">${item('a', nested)}${item('off', 'text', true)}${item('c')}</div>`)
  try {
    await opened.page.focus('#a')
    const visited = []
    for (const key of ['ArrowDown', 'ArrowDown', 'ArrowUp', 'Home', 'End']) {
      await opened.page.keyboard.press(key)
      visited.push(await opened.page.evaluate(() => document.activeElement.id))
    }
    assert.deepEqual(visited, ['c', 'a', 'c', 'a', 'c'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('the chevron stays clear of an extra area wider than the initial reserve', async () => {
  const extra = '<div class="kxed-collapse-extra"><button style="width: 90px">Edit</button><button style="width: 90px">Delete</button></div>'
  const opened = await open(`<div class="kxed-collapse" data-kxed-surface="plain">${item('a').replace('class="kxed-collapse-item"', 'class="kxed-collapse-item kxed-collapse-has-extra"').replace('</details>', `</details>${extra}`)}</div>`)
  try {
    await opened.page.waitForFunction(() => document.querySelector('.kxed-collapse-chevron').getBoundingClientRect().right <= document.querySelector('.kxed-collapse-extra').getBoundingClientRect().left)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('the default look follows the Mantine Accordion measurements', async () => {
  const opened = await open(`<div class="kxed-collapse" data-kxed-surface="plain">${item('a')}${item('off', 'text', true)}</div>`)
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const style = (selector) => getComputedStyle(document.querySelector(selector))
        return {
          height: Math.round(document.getElementById('a').getBoundingClientRect().height),
          padding: [style('#a').paddingLeft, style('.kxed-collapse-body').paddingTop, style('.kxed-collapse-body').paddingBottom],
          chevron: [style('#a .kxed-collapse-chevron').width, style('#a .kxed-collapse-chevron').rotate],
          disabled: style('#off').opacity,
        }
      })
    assert.deepEqual(await read(), { height: 49, padding: ['16px', '5px', '16px'], chevron: ['15px', 'none'], disabled: '0.4' })
    await opened.page.click('#a')
    await opened.page.waitForFunction(() => getComputedStyle(document.querySelector('#a .kxed-collapse-chevron')).rotate === '180deg')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
