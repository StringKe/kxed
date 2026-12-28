import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, reaches } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const assetCss = (name) => readFileSync(ASSETS + name, 'utf8')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function withPage(body, run, options) {
  const opened = await openPage(browser, body, options)
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const SWITCHER = `
<div id="switcher" class="kxed-fly-app-switcher" data-kxed-switcher-mode="launcher" data-kxed-switcher-open="false"
     x-data="kxedAppSwitcher()" x-bind:data-kxed-switcher-open="openAttr"
     x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
  <button id="trigger" type="button" class="kxed-fly-app-switcher-trigger"
          aria-haspopup="dialog" aria-controls="panel" aria-expanded="false"
          x-ref="trigger" x-bind:aria-expanded="openAttr"
          x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)">Hub</button>
  <div id="panel" class="kxed-fly-app-switcher-panel" role="dialog" tabindex="-1"
       x-ref="panel" x-show="open" x-cloak x-on:keydown="panelKey($event)">
    <div class="kxed-fly-app-switcher-search">
      <input id="search" type="search" x-ref="search" x-model="query" x-on:input="onSearch()">
      <button id="clear" type="button" x-show="hasQuery" x-on:click="clearSearch()">Clear</button>
    </div>
    <section id="cat-core" data-kxed-app-category="">
      <a id="app-hub" class="kxed-fly-app-item" href="/hub" data-kxed-app-item="" data-kxed-app-search="hub gw_hub core">Hub</a>
    </section>
    <section id="cat-growth" data-kxed-app-category="">
      <div id="folder-mini" class="kxed-fly-app-folder" data-kxed-app-folder="folder-1-0" data-kxed-folder-open="false">
        <button id="folder-btn" type="button" class="kxed-fly-app-folder-trigger"
                aria-expanded="false" x-on:click="toggleFolder($event)">MiniApps</button>
        <div id="folder-body" class="kxed-fly-app-folder-body" inert>
          <a id="app-oracle" class="kxed-fly-app-item" href="/oracle" data-kxed-app-item=""
             data-kxed-app-search="shubh oracle gw_miniapp_shubh_oracle miniapps">Shubh Oracle</a>
        </div>
      </div>
    </section>
    <p id="empty" x-show="empty" x-cloak>No matching applications</p>
  </div>
</div>
`

test('kxedAppSwitcher works under Alpine CSP: search auto-expands folders, clear/Escape restores state', async () => {
  await withPage(SWITCHER, async (page) => {
    await page.click('#trigger')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'true')
    assert.equal(await page.getAttribute('#trigger', 'aria-expanded'), 'true')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'false')
    assert.equal(await page.evaluate(() => document.getElementById('folder-body').hasAttribute('inert')), true)

    // 搜索命中折叠子目录中的 MiniApp -> 自动展开目录并隐藏未命中分类
    await page.fill('#search', 'shubh')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'true')
    assert.equal(await page.evaluate(() => document.getElementById('folder-body').hasAttribute('inert')), false)
    assert.equal(await page.evaluate(() => document.getElementById('cat-core').hidden), true)
    assert.equal(await page.evaluate(() => document.getElementById('app-oracle').hidden), false)
    assert.equal(await page.isVisible('#empty'), false)

    // 搜索无命中 -> 显示空态
    await page.fill('#search', 'not-found-app')
    await reaches(page, '#empty', true)
    assert.equal(await page.isVisible('#empty'), true)

    // 首次 Escape 清空搜索并恢复目录原始折叠态，不关闭面板
    await page.keyboard.press('Escape')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'true')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'false')
    assert.equal(await page.evaluate(() => document.getElementById('cat-core').hidden), false)

    // 手动点击目录按钮展开，面板保持打开
    await page.click('#folder-btn')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'true')
    assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'true')

    // 二次 Escape 关闭面板并归还焦点至 trigger
    await page.keyboard.press('Escape')
    assert.equal(await page.getAttribute('#switcher', 'data-kxed-switcher-open'), 'false')
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'trigger')
  })
})

const grid = (columns) => `
<div id="switcher" x-data="kxedAppSwitcher()" x-on:click.outside="close()" x-on:keydown.escape="escape($event)" x-on:focusout="focusLeave($event)">
  <button id="trigger" type="button" aria-haspopup="dialog" x-ref="trigger" x-on:click="toggle()">Hub</button>
  <div id="panel" role="dialog" tabindex="-1" x-ref="panel" x-show="open" x-cloak x-on:keydown="panelKey($event)">
    <div style="display:grid;grid-template-columns:repeat(${columns},8rem);gap:4px">
      ${Array.from({ length: columns * 3 }, (_, i) => `<a id="a${i}" class="kxed-fly-app-item" href="/a${i}" data-kxed-app-item="">A${i}</a>`).join('')}
    </div>
  </div>
</div>
<button id="outside" type="button">Outside</button>
`

test('kxedAppSwitcher moves by grid cell with the arrow keys and closes when focus leaves the panel', async () => {
  for (const columns of [2, 3, 4]) {
    await withPage(grid(columns), async (page) => {
      await page.click('#trigger')
      await reaches(page, '#panel', true)
      for (let i = 0; i < columns * 3; i++) {
        const last = columns * 3 - 1
        const targets = { ArrowDown: i + columns > last ? 0 : i + columns, ArrowUp: i < columns ? last : i - columns, ArrowRight: Math.min(last, i + 1), ArrowLeft: Math.max(0, i - 1) }
        for (const [key, target] of Object.entries(targets)) {
          await page.focus(`#a${i}`)
          await page.keyboard.press(key)
          assert.equal(await page.evaluate(() => document.activeElement?.id), `a${target}`, JSON.stringify({ columns, i, key }))
        }
      }
      await page.focus('#outside')
      await reaches(page, '#panel', false)
    })
  }
})

test('kxedAppSwitcher flips left and right arrows in rtl', async () => {
  await withPage(grid(3).replace('<div id="panel"', '<div dir="rtl" id="panel"'), async (page) => {
    const active = () => page.evaluate(() => document.activeElement?.id)
    await page.click('#trigger')
    await reaches(page, '#panel', true)
    await page.focus('#a2')
    await page.keyboard.press('ArrowRight')
    assert.equal(await active(), 'a1')
    await page.keyboard.press('ArrowLeft')
    assert.equal(await active(), 'a2')
  })
})

const MOBILE_DRAWER = `
<div class="kxed-fly">
  <div id="layout" class="kxed-panel" data-kxed-layout="side" data-kxed-sidebar="open" data-kxed-sidebar-collapsible="true"
       x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-on:keydown.tab.window="trap($event)"
       x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'"
       x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'"
       x-bind:data-kxed-sidebar-ready="ready">
    <div id="backdrop" class="kxed-panel-backdrop" x-cloak x-show="narrow && sidebar" x-on:click="close()" aria-hidden="true"></div>
    <aside id="kxed-panel-sidebar" class="kxed-panel-sidebar" x-ref="sidebar" x-on:click="closeOnLink($event)">
      <div id="sidebar-header" class="kxed-panel-sidebar-header">
        <div id="switcher" class="kxed-fly-app-switcher" data-kxed-switcher-mode="launcher" data-kxed-switcher-open="false"
             x-data="kxedAppSwitcher()" x-bind:data-kxed-switcher-open="openAttr"
             x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
          <button id="trigger" type="button" class="kxed-fly-app-switcher-trigger"
                  aria-haspopup="dialog" aria-controls="panel" aria-expanded="false"
                  x-ref="trigger" x-bind:aria-expanded="openAttr"
                  x-on:click="toggle()"><span class="kxed-fly-app-switcher-label">Isobay 浏览器总控平台</span></button>
          <div id="panel" class="kxed-fly-app-switcher-panel" role="dialog" tabindex="-1"
               x-ref="panel" x-show="open" x-cloak x-on:keydown="panelKey($event)">
            <div class="kxed-fly-app-switcher-search">
              <input id="search" class="kxed-fly-app-switcher-search-input" type="search" x-ref="search" x-model="query" x-on:input="onSearch()">
              <button id="clear" class="kxed-fly-app-switcher-search-clear" type="button" x-show="hasQuery" x-on:click="clearSearch()">×</button>
            </div>
            <div id="panel-body" class="kxed-fly-app-switcher-body">
              <section id="cat-core" class="kxed-fly-app-category" data-kxed-app-category="">
                <div class="kxed-fly-app-category-header"><span class="kxed-fly-app-category-title">核心业务</span></div>
                <div class="kxed-fly-app-switcher-group">
                  <a id="app-isobay" class="kxed-fly-app-item kxed-fly-app-current" href="/isobay" data-kxed-app-item="" data-kxed-app-search="isobay 浏览器总控">
                    <span class="kxed-fly-app-meta">
                      <span class="kxed-fly-app-name">Isobay 浏览器总控</span>
                      <span class="kxed-fly-app-description">WG / 9Nice 平台网关与多环境浏览器调度中心</span>
                    </span>
                  </a>
                </div>
              </section>
              <section id="cat-growth" class="kxed-fly-app-category" data-kxed-app-category="">
                <div class="kxed-fly-app-category-header"><span class="kxed-fly-app-category-title">增长矩阵</span></div>
                <div class="kxed-fly-app-switcher-group">
                  <div id="folder-mini" class="kxed-fly-app-folder" data-kxed-app-folder="folder-1-0" data-kxed-folder-open="false">
                    <button id="folder-btn" type="button" class="kxed-fly-app-folder-trigger" aria-expanded="false" x-on:click="toggleFolder($event)">
                      <span class="kxed-fly-app-folder-name">MiniApps</span>
                    </button>
                    <div id="folder-body" class="kxed-fly-app-folder-body" inert>
                      <div class="kxed-fly-app-folder-items">
                        <div class="kxed-fly-app-folder-list">
                          <a id="app-oracle" class="kxed-fly-app-item" href="/oracle" data-kxed-app-item="" data-kxed-app-search="shubh oracle miniapps">
                            <span class="kxed-fly-app-meta"><span class="kxed-fly-app-name">Shubh Oracle</span></span>
                          </a>
                        </div>
                      </div>
                    </div>
                  </div>
                </div>
              </section>
            </div>
            <p id="empty" class="kxed-fly-app-switcher-empty" x-show="empty" x-cloak>No matching applications</p>
          </div>
        </div>
        <button id="drawer-close" type="button" class="kxed-panel-sidebar-close" aria-label="Close" x-on:click="close()">×</button>
      </div>
      <div class="kxed-panel-sidebar-body">
        <nav class="kxed-navigation">
          <a id="nav-home" class="kxed-nav-item" href="#home"><span class="kxed-nav-item-label">概览</span></a>
          <a id="nav-users" class="kxed-nav-item" href="#users"><span class="kxed-nav-item-label">用户管理</span></a>
        </nav>
      </div>
    </aside>
    <div class="kxed-panel-main">
      <header class="kxed-panel-topbar">
        <button id="drawer-toggle" type="button" class="kxed-panel-toggle" x-ref="toggle" x-on:click="toggle()">☰</button>
      </header>
      <main id="kxed-main-content" class="kxed-panel-content">Main</main>
    </div>
  </div>
</div>
`

test('mobile drawer (390x844): app switcher overlays full drawer width without displacing close button', async () => {
  const files = {
    '/tokens.css': { type: 'text/css', body: assetCss('tokens.css') },
    '/tokens-components.css': { type: 'text/css', body: assetCss('tokens-components.css') },
    '/livecell.css': { type: 'text/css', body: assetCss('livecell.css') },
    '/panel.css': { type: 'text/css', body: assetCss('panel.css') },
    '/panel-navigation.css': { type: 'text/css', body: assetCss('panel-navigation.css') },
    '/app-switcher.css': { type: 'text/css', body: assetCss('app-switcher.css') },
  }
  const head =
    '<link rel="stylesheet" href="/tokens.css"><link rel="stylesheet" href="/tokens-components.css"><link rel="stylesheet" href="/livecell.css"><link rel="stylesheet" href="/panel.css"><link rel="stylesheet" href="/panel-navigation.css"><link rel="stylesheet" href="/app-switcher.css"><style>body{margin:0}</style>'
  await withPage(
    MOBILE_DRAWER,
    async (page) => {
      await page.waitForFunction(() => document.getElementById('layout')?.dataset.kxedSidebarReady === 'true')
      await page.click('#drawer-toggle')
      await page.waitForFunction(() => document.getElementById('layout')?.dataset.kxedDrawer === 'open')
      await nextFrame(page)

      await page.click('#trigger')
      await reaches(page, '#panel', true)
      await nextFrame(page)

      for (const width of [390, 350, 372, 373, 390]) {
        await page.setViewportSize({ width, height: 844 })
        await nextFrame(page)
        const metrics = await page.evaluate(() => {
          const sidebar = document.getElementById('kxed-panel-sidebar')
          const header = document.getElementById('sidebar-header')
          const close = document.getElementById('drawer-close')
          const panel = document.getElementById('panel')
          const body = document.getElementById('panel-body')
          const panelStyle = getComputedStyle(panel)
          return {
            sidebarRect: sidebar.getBoundingClientRect().toJSON(),
            sidebarClientWidth: sidebar.clientWidth,
            headerRect: header.getBoundingClientRect().toJSON(),
            closeRect: close.getBoundingClientRect().toJSON(),
            panelRect: panel.getBoundingClientRect().toJSON(),
            panelScrollOverflow: panel.scrollWidth - panel.clientWidth,
            bodyScrollOverflow: body.scrollWidth - body.clientWidth,
            boxShadow: panelStyle.boxShadow,
            borderRadius: panelStyle.borderRadius,
          }
        })

        assert.ok(Math.abs(metrics.sidebarRect.width - Math.min(320, width * 0.86)) <= 1, `${width}px viewport: unexpected drawer width ${metrics.sidebarRect.width}`)
        // 关闭按钮 × 稳稳留在顶部 header 内，不被切换器撑高错位
        assert.ok(metrics.closeRect.top < 72, `close button drifted down: top=${metrics.closeRect.top}`)
        assert.ok(metrics.headerRect.height < 72, `sidebar header stretched: height=${metrics.headerRect.height}`)
        assert.ok(metrics.closeRect.bottom <= metrics.headerRect.bottom + 1, `close button outside header`)
        // 切换器面板铺满整个抽屉宽度（不被 × 挤窄），从顶栏下方铺到底部且无套娃阴影与横向溢出
        assert.ok(Math.abs(metrics.panelRect.width - metrics.sidebarClientWidth) <= 2, `panel width ${metrics.panelRect.width} != sidebar clientWidth ${metrics.sidebarClientWidth}`)
        assert.ok(metrics.panelRect.top >= metrics.headerRect.bottom, `panel overlaps header: top=${metrics.panelRect.top}, headerBottom=${metrics.headerRect.bottom}`)
        assert.ok(metrics.panelRect.bottom >= 840, `panel does not fill drawer height: bottom=${metrics.panelRect.bottom}`)
        assert.equal(metrics.boxShadow, 'none')
        assert.equal(metrics.borderRadius, '0px')
        assert.ok(metrics.panelScrollOverflow <= 1, `panel horizontal overflow: ${metrics.panelScrollOverflow}`)
        assert.ok(metrics.bodyScrollOverflow <= 1, `panel body horizontal overflow: ${metrics.bodyScrollOverflow}`)
      }

      // 搜索命中自动展开二级目录，清空恢复折叠，手动展开正常
      await page.fill('#search', 'shubh')
      assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'true')
      assert.equal(await page.evaluate(() => document.getElementById('app-oracle').hidden), false)
      await page.click('#clear')
      assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'false')
      await page.click('#folder-btn')
      assert.equal(await page.getAttribute('#folder-mini', 'data-kxed-folder-open'), 'true')

      // 关闭切换器后导航菜单正常可见可点
      await page.click('#trigger')
      await reaches(page, '#panel', false)
      assert.equal(await page.isVisible('#nav-home'), true)
      await page.click('#nav-home')
      assert.equal(await page.evaluate(() => location.hash), '#home')
    },
    { head, files, viewport: { width: 390, height: 844 } },
  )
})
