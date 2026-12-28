import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, expect, test } from 'vite-plus/test'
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

const items = Array.from({ length: 40 }, (_, i) => `<a href="/p${i}" class="kxed-nav-item"${i === 36 ? ' aria-current="page" id="current"' : ''} style="display:block;height:32px">Item ${i}</a>`).join('')
const body = `<div class="kxed-panel" x-data="kxedSidebar()"><aside class="kxed-panel-sidebar"><div class="kxed-panel-sidebar-body">${items}</div></aside><main style="height:3000px">page</main></div>`

const short = (index) => Array.from({ length: 6 }, (_, i) => `<a href="/p${i}" class="kxed-nav-item"${i === index ? ' aria-current="page" id="current"' : ''} style="display:block;height:32px">Item ${i}</a>`).join('')
const shortBody = (index) => `<div class="kxed-panel" x-data="kxedSidebar()"><aside class="kxed-panel-sidebar"><div class="kxed-panel-sidebar-header" style="height:40px">Brand</div><div class="kxed-panel-sidebar-body">${short(index)}</div></aside><main style="height:3000px">page</main></div>`

// 当前项要落在中段滚动区之内；只有中段自己滚，侧栏整体与整页都不动，页头留在原位。
const revealed = () => {
  const aside = document.querySelector('.kxed-panel-sidebar')
  const box = document.querySelector('.kxed-panel-sidebar-body').getBoundingClientRect()
  const item = document.querySelector('#current').getBoundingClientRect()
  return item.top >= box.top && item.bottom <= box.bottom && box.bottom <= window.innerHeight && aside.scrollTop === 0 && window.scrollY === 0
}

async function openShort(height, index = 5) {
  return openPage(browser, shortBody(index), {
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

test('不同矮视口与初始选项下只滚侧栏中段，页头与整页保持位置', async () => {
  for (const height of [130, 155, 180]) {
    for (const index of [0, 5]) {
      const opened = await openShort(height, index)
      try {
        await expect
          .poll(
            () =>
              opened.page.evaluate(() => {
                const scroller = document.querySelector('.kxed-panel-sidebar-body')
                const box = scroller.getBoundingClientRect()
                const item = document.querySelector('#current').getBoundingClientRect()
                return [scroller.scrollHeight > scroller.clientHeight, scroller.scrollTop > 0, item.top >= box.top && item.bottom <= box.bottom, document.querySelector('.kxed-panel-sidebar-header').getBoundingClientRect().top, document.querySelector('.kxed-panel-sidebar').scrollTop, window.scrollY]
              }),
            { timeout: 2000 },
          )
          .toEqual([true, index === 5, true, 12, 0, 0])
        assert.deepEqual(await opened.failures(), [])
      } finally {
        await opened.close()
      }
    }
  }
})
