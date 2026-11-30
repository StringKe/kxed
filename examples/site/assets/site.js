// kxed.dev 的页面交互：代码与章节锚点复制反馈、换页定位、窄屏抽屉精准居中、TOC 平滑滚动高亮与表格阴影检测。
;(function () {
  var COPIED_MS = 1500
  var TOC_LEAD = 64
  var tocQueued = false

  function siteCopy() {
    var timer = 0
    return {
      done: false,
      idle: function () { return !this.done },
      label: function () { return this.done ? '已复制' : '复制代码' },
      shortLabel: function () { return this.done ? '已复制' : '复制' },
      copiedAttr: function () { return this.done ? 'true' : 'false' },
      copy: function () {
        var self = this
        self.done = true
        window.clearTimeout(timer)
        timer = window.setTimeout(function () { self.done = false }, COPIED_MS)
      },
    }
  }

  function currentThemeMode() {
    var attr = document.documentElement.getAttribute('data-kxed-theme')
    return attr === 'light' || attr === 'dark' ? attr : 'system'
  }

  function siteTheme() {
    return {
      mode: currentThemeMode(),
      observer: null,
      init: function () {
        var self = this
        self.mode = this.$theme ? this.$theme.mode : currentThemeMode()
        self.observer = new MutationObserver(function () { self.mode = currentThemeMode() })
        self.observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-kxed-theme'] })
      },
      destroy: function () {
        if (this.observer) this.observer.disconnect()
      },
      isLight: function () { return this.mode === 'light' },
      isDark: function () { return this.mode === 'dark' },
      isSystem: function () { return this.mode !== 'light' && this.mode !== 'dark' },
      cycle: function () {
        var next = this.mode === 'light' ? 'dark' : this.mode === 'dark' ? 'system' : 'light'
        this.mode = this.$theme ? this.$theme.set(next) : (document.documentElement.setAttribute('data-kxed-theme', next), next)
      },
      label: function () {
        if (this.mode === 'light') return '配色：浅色，点击切换到深色'
        if (this.mode === 'dark') return '配色：深色，点击切换到跟随系统'
        return '配色：跟随系统，点击切换到浅色'
      },
      title: function () {
        if (this.mode === 'light') return '浅色'
        if (this.mode === 'dark') return '深色'
        return '跟随系统'
      },
    }
  }

  function siteTabs(initial) {
    return {
      active: initial,
      select: function (id) { this.active = id },
      isSelected: function (id) { return this.active === id },
      ariaSelected: function (id) { return this.active === id ? 'true' : 'false' },
      tabKey: function (event) {
        var list = event.currentTarget
        var tabs = list ? Array.prototype.slice.call(list.querySelectorAll('[role="tab"]')) : []
        var idx = tabs.indexOf(event.target)
        if (idx < 0 || tabs.length < 2) return
        var next = -1
        if (event.key === 'ArrowRight') next = (idx + 1) % tabs.length
        else if (event.key === 'ArrowLeft') next = (idx - 1 + tabs.length) % tabs.length
        else if (event.key === 'Home') next = 0
        else if (event.key === 'End') next = tabs.length - 1
        if (next < 0) return
        event.preventDefault()
        tabs[next].focus()
        tabs[next].click()
      },
    }
  }

  function siteMobileToc() {
    return {
      open: false,
      toggle: function () { this.open = !this.open },
      close: function () { this.open = false },
      expanded: function () { return this.open ? 'true' : 'false' },
    }
  }

  document.addEventListener('alpine:init', function () {
    window.Alpine.data('siteCopy', siteCopy)
    window.Alpine.data('siteTheme', siteTheme)
    window.Alpine.data('siteTabs', siteTabs)
    window.Alpine.data('siteMobileToc', siteMobileToc)
  })

  var leaving = null
  window.addEventListener('kxed:page.changed', function () { leaving = window.scrollY })
  window.addEventListener('kxed:message.received', function () {
    if (leaving === null) return
    var unchanged = window.scrollY === leaving
    leaving = null
    if (unchanged && !window.location.hash) window.scrollTo(window.scrollX, 0)
    revealCurrent()
  })

  function revealCurrent() {
    var sidebar = document.querySelector('.site-sidebar')
    var current = sidebar && (sidebar.querySelector('[aria-current="location"]') || sidebar.querySelector('[aria-current="page"]'))
    if (!current) return
    var box = sidebar.getBoundingClientRect()
    var item = current.getBoundingClientRect()
    if (item.top < box.top + 24 || item.bottom > box.bottom - 24) {
      sidebar.scrollTop += item.top - box.top - box.height / 2 + item.height / 2
    }
  }

  // 窄屏抽屉：扣除吸顶标题栏与吸顶栏目胶囊条高度，把当前激活文档居中到下方可视区域。
  function revealInDrawer(drawer) {
    var body = drawer.querySelector('.kxed-drawer-panel')
    var nav = drawer.querySelector('.site-sidebar-nav:not(.site-sidebar-sections)')
    var scope = nav || drawer
    var current = scope.querySelector('[aria-current="location"]') || scope.querySelector('[aria-current="page"]')
    if (!body || !current) return
    var head = drawer.querySelector('.kxed-drawer-header')
    var sections = drawer.querySelector('.site-sidebar-sections')
    var topInset = (head ? head.offsetHeight : 0) + (sections ? sections.offsetHeight : 0)
    var box = body.getBoundingClientRect()
    var item = current.getBoundingClientRect()
    var visibleHeight = Math.max(120, box.height - topInset)
    var targetTop = box.top + topInset + visibleHeight / 2 - item.height / 2
    body.scrollTop += item.top - targetTop
  }

  new MutationObserver(function (records) {
    records.forEach(function (record) {
      var target = record.target
      if (target instanceof Element && target.classList.contains('kxed-drawer') && target.style.display !== 'none') {
        window.requestAnimationFrame(function () { revealInDrawer(target) })
        target.addEventListener('animationend', function () { revealInDrawer(target) }, { once: true })
        target.addEventListener('transitionend', function () { revealInDrawer(target) }, { once: true })
      }
    })
  }).observe(document.documentElement, { attributes: true, attributeFilter: ['style'], subtree: true })

  function syncTocNow() {
    tocQueued = false
    var links = document.querySelectorAll('.site-toc-link')
    var mobileLinks = document.querySelectorAll('.site-toc-mobile-link')
    if (links.length === 0 && mobileLinks.length === 0) return
    var header = document.querySelector('.site-header')
    var line = (header ? header.offsetHeight : 0) + TOC_LEAD
    var scroller = document.scrollingElement || document.documentElement
    var atEnd = scroller.scrollHeight > window.innerHeight && window.scrollY + window.innerHeight >= scroller.scrollHeight - 2
    var activeId = null
    var activeText = ''
    var source = links.length > 0 ? links : mobileLinks
    Array.prototype.forEach.call(source, function (link) {
      var id = link.getAttribute('data-site-toc-target')
      var target = id && document.getElementById(id)
      if (target && (atEnd || target.getBoundingClientRect().top <= line)) {
        activeId = id
        activeText = link.textContent || ''
      }
    })
    var list = document.querySelector('.site-toc-list')
    var activeDesktop = null
    Array.prototype.forEach.call(links, function (link) {
      if (link.getAttribute('data-site-toc-target') === activeId) {
        link.setAttribute('aria-current', 'location')
        activeDesktop = link
      } else {
        link.removeAttribute('aria-current')
      }
    })
    if (list) {
      if (activeDesktop) {
        list.style.setProperty('--toc-y', activeDesktop.offsetTop + 'px')
        list.style.setProperty('--toc-h', String(Math.max(1, activeDesktop.offsetHeight)))
        list.style.setProperty('--toc-on', '1')
        var tocAside = list.closest('.site-toc')
        if (tocAside && tocAside.scrollHeight > tocAside.clientHeight) {
          var abox = tocAside.getBoundingClientRect()
          var lbox = activeDesktop.getBoundingClientRect()
          if (lbox.top < abox.top + 24 || lbox.bottom > abox.bottom - 24) {
            tocAside.scrollTop += lbox.top - abox.top - abox.height / 2
          }
        }
      } else {
        list.style.setProperty('--toc-on', '0')
      }
    }
    Array.prototype.forEach.call(mobileLinks, function (link) {
      if (link.getAttribute('data-site-toc-target') === activeId) link.setAttribute('aria-current', 'location')
      else link.removeAttribute('aria-current')
    })
    var badge = document.querySelector('[data-site-toc-current]')
    if (badge) badge.textContent = activeText
  }

  function syncToc() {
    if (tocQueued) return
    tocQueued = true
    window.requestAnimationFrame(syncTocNow)
  }

  document.addEventListener('click', function (event) {
    if (!(event.target instanceof Element)) return
    var inDrawerLink = event.target.closest('.kxed-drawer-panel a[href]')
    if (inDrawerLink && window.$kxed && window.$kxed.fields) window.$kxed.fields.set('$drawer.docs-nav', false)
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return

    var anchor = event.target.closest('.site-heading-anchor')
    if (anchor) {
      var hash = anchor.getAttribute('href') || ''
      var heading = hash.startsWith('#') ? document.getElementById(decodeURIComponent(hash.slice(1))) : null
      if (heading) {
        event.preventDefault()
        var calmAnchor = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches
        heading.scrollIntoView({ behavior: calmAnchor ? 'auto' : 'smooth', block: 'start' })
        history.replaceState(history.state, '', hash)
        var fullUrl = window.location.origin + window.location.pathname + hash
        if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
          navigator.clipboard.writeText(fullUrl).catch(function () {})
        }
        anchor.setAttribute('data-copied', 'true')
        window.setTimeout(function () { anchor.removeAttribute('data-copied') }, COPIED_MS)
      }
      return
    }

    var link = event.target.closest('.site-toc-link, .site-toc-mobile-link')
    var target = link && document.getElementById(link.getAttribute('data-site-toc-target'))
    if (!target) return
    event.preventDefault()
    var calm = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches
    target.scrollIntoView({ behavior: calm ? 'auto' : 'smooth', block: 'start' })
    history.replaceState(history.state, '', link.getAttribute('href'))
  })

  function updateTableScroll(tableBox) {
    var over = tableBox.scrollWidth > tableBox.clientWidth + 1
    tableBox.setAttribute('data-overflow', String(over))
    tableBox.setAttribute('data-scroll-left', String(over && tableBox.scrollLeft > 2))
    tableBox.setAttribute('data-scroll-right', String(over && tableBox.scrollLeft + tableBox.clientWidth < tableBox.scrollWidth - 2))
  }

  function markOverflow() {
    document.querySelectorAll('.site-code pre').forEach(function (pre) {
      var holder = pre.closest('.site-code')
      if (holder) holder.setAttribute('data-overflow', String(pre.scrollWidth > pre.clientWidth + 1))
    })
    document.querySelectorAll('.site-prose .site-table').forEach(function (box) {
      updateTableScroll(box)
      if (!box.hasAttribute('data-scroll-bound')) {
        box.setAttribute('data-scroll-bound', 'true')
        box.addEventListener('scroll', function () { updateTableScroll(box) }, { passive: true })
      }
    })
  }

  function labelCells() {
    document.querySelectorAll('.site-prose table').forEach(function (table) {
      var heads = Array.prototype.map.call(table.querySelectorAll('thead th'), function (th) { return th.textContent.trim() })
      if (heads.length < 3) return
      table.classList.add('site-table-stack')
      table.querySelectorAll('tbody tr').forEach(function (row) {
        Array.prototype.forEach.call(row.children, function (cell, index) { cell.setAttribute('data-label', heads[index] || '') })
      })
    })
  }

  window.addEventListener('scroll', syncToc, { passive: true })
  window.addEventListener('resize', function () { syncToc(); markOverflow() })
  window.addEventListener('kxed:morph.updated', function () {
    var openDrawer = window.$kxed && window.$kxed.fields && window.$kxed.fields.get('$drawer.docs-nav')
    if (openDrawer === true || openDrawer === 'true') {
      var drawer = document.querySelector('.kxed-drawer[x-cloak]')
      if (drawer) drawer.removeAttribute('x-cloak')
    }
    labelCells()
    markOverflow()
    syncToc()
  })
  window.addEventListener('kxed:message.received', syncToc)

  function ready() {
    revealCurrent()
    labelCells()
    markOverflow()
    syncTocNow()
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', ready)
  else ready()
})()
