import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, expect, test } from 'vite-plus/test'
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
const shortBody = `<div class="kxed-panel" x-data="kxedSidebar()"><aside class="kxed-panel-sidebar"><div class="kxed-panel-sidebar-header" style="height:40px">Brand</div><div class="kxed-panel-sidebar-body">${short}</div></aside><main style="height:3000px">page</main></div>`

// 当前项要落在中段滚动区之内；只有中段自己滚，侧栏整体与整页都不动，页头留在原位。
const revealed = () => {
  const aside = document.querySelector('.kxed-panel-sidebar')
  const box = document.querySelector('.kxed-panel-sidebar-body').getBoundingClientRect()
  const item = document.querySelector('#current').getBoundingClientRect()
  return item.top >= box.top && item.bottom <= box.bottom && box.bottom <= window.innerHeight && aside.scrollTop === 0 && window.scrollY === 0
}

async function openShort(height) {
  return openPage(browser, shortBody, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css') } },
    viewport: { width: 1280, height },
  })
}

test('多次缩放和切换入口后，当前项都完整落在视口内', async () => {
  const { page, close } = await openShort(600)
  try {
    for (const [height, index] of [
      [180, 5],
      [130, 0],
      [210, 4],
      [145, 1],
    ]) {
      await page.setViewportSize({ width: 1280, height })
      await page.evaluate((which) => {
        const current = document.querySelector('[aria-current]')
        const next = document.querySelectorAll('.kxed-nav-item')[which]
        if (current === next) return
        current.removeAttribute('aria-current')
        next.setAttribute('aria-current', 'page')
      }, index)
      await expect
        .poll(
          () =>
            page.evaluate(() => {
              const { top, bottom } = document.querySelector('[aria-current]').getBoundingClientRect()
              return Math.max(0, -top, bottom - window.innerHeight)
            }),
          { timeout: 2500 },
        )
        .toBe(0)
    }
  } finally {
    await close()
  }
})

test('加载后窗口才缩矮到侧栏要滚动时，当前项跟着滚进可见区', async () => {
  const opened = await openShort(600)
  try {
    const { page } = opened
    await page.setViewportSize({ width: 1280, height: 130 })
    await page.waitForFunction(revealed)
  } finally {
    await opened.close()
  }
})

test('站内导航换了当前项后，新的当前项滚进可见区', async () => {
  const opened = await openShort(130)
  try {
    const { page } = opened
    await page.waitForFunction(revealed)
    await page.evaluate(() => {
      const old = document.querySelector('#current')
      old.removeAttribute('id')
      old.removeAttribute('aria-current')
      const first = document.querySelector('.kxed-nav-item')
      first.id = 'current'
      first.setAttribute('aria-current', 'page')
    })
    await page.waitForFunction(revealed)
  } finally {
    await opened.close()
  }
})

test('侧栏当前项在视口外时加载后滚进可见区，整页不滚', async () => {
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css') } },
    viewport: { width: 1280, height: 600 },
  })
  try {
    const { page } = opened
    await page.waitForFunction(revealed)
  } finally {
    await opened.close()
  }
})

test('视口高 130 加载时只滚侧栏中段把当前项滚进可视区，页头不动，整页不滚', async () => {
  const opened = await openShort(130)
  try {
    const { page } = opened
    await page.waitForFunction(revealed)
    const state = await page.evaluate(() => {
      const scroller = document.querySelector('.kxed-panel-sidebar-body')
      const box = scroller.getBoundingClientRect()
      const item = document.querySelector('#current').getBoundingClientRect()
      return {
        clipped: scroller.scrollHeight > scroller.clientHeight,
        inside: item.top >= box.top && item.bottom <= box.bottom,
        headerTop: document.querySelector('.kxed-panel-sidebar-header').getBoundingClientRect().top,
        asideScroll: document.querySelector('.kxed-panel-sidebar').scrollTop,
        pageScroll: window.scrollY,
      }
    })
    assert.deepEqual(state, { clipped: true, inside: true, headerTop: 12, asideScroll: 0, pageScroll: 0 })
  } finally {
    await opened.close()
  }
})
