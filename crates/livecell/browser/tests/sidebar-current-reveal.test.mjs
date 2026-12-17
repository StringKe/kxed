import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const items = Array.from({ length: 40 }, (_, i) => `<a href="/p${i}" class="kxed-nav-item"${i === 36 ? ' aria-current="page" id="current"' : ''} style="display:block;height:32px">Item ${i}</a>`).join('')
const body = `<div class="kxed-panel" x-data="kxedSidebar()"><aside class="kxed-panel-sidebar"><div class="kxed-panel-sidebar-body">${items}</div></aside><main style="height:3000px">page</main></div>`

const short = Array.from({ length: 6 }, (_, i) => `<a href="/p${i}" class="kxed-nav-item"${i === 5 ? ' aria-current="page" id="current"' : ''} style="display:block;height:32px">Item ${i}</a>`).join('')
const shortBody = `<div class="kxed-panel" x-data="kxedSidebar()"><aside class="kxed-panel-sidebar"><div class="kxed-panel-sidebar-header" style="height:40px">Brand</div><div class="kxed-panel-sidebar-body">${short}</div></aside><main>page</main></div>`

const insideAside = () => {
  const aside = document.querySelector('.kxed-panel-sidebar')
  const box = aside.getBoundingClientRect()
  const item = document.querySelector('#current').getBoundingClientRect()
  return aside.scrollHeight > aside.clientHeight && item.top >= box.top && item.bottom <= box.bottom
}

async function openShort(height) {
  return openPage(browser, shortBody, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'livecell.css', 'panel.css') } },
    viewport: { width: 1280, height },
  })
}

test('加载后窗口才缩矮到侧栏要滚动时，当前项跟着滚进可见区', async () => {
  const opened = await openShort(600)
  try {
    const { page } = opened
    await page.setViewportSize({ width: 1280, height: 130 })
    await page.waitForFunction(insideAside)
  } finally {
    await opened.close()
  }
})

test('站内导航换了当前项后，新的当前项滚进可见区', async () => {
  const opened = await openShort(130)
  try {
    const { page } = opened
    await page.waitForFunction(insideAside)
    await page.evaluate(() => {
      const old = document.querySelector('#current')
      old.removeAttribute('id')
      old.removeAttribute('aria-current')
      const first = document.querySelector('.kxed-nav-item')
      first.id = 'current'
      first.setAttribute('aria-current', 'page')
    })
    await page.waitForFunction(insideAside)
  } finally {
    await opened.close()
  }
})

test('侧栏当前项在视口外时加载后滚进可见区，整页不滚', async () => {
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'livecell.css', 'panel.css') } },
    viewport: { width: 1280, height: 600 },
  })
  try {
    const { page } = opened
    await page.waitForFunction(() => document.querySelector('.kxed-panel-sidebar').scrollTop > 0)
    const state = await page.evaluate(() => {
      const aside = document.querySelector('.kxed-panel-sidebar').getBoundingClientRect()
      const item = document.querySelector('#current').getBoundingClientRect()
      return { inside: item.top >= aside.top && item.bottom <= aside.bottom, pageScroll: window.scrollY }
    })
    assert.equal(state.inside, true)
    assert.equal(state.pageScroll, 0)
  } finally {
    await opened.close()
  }
})
