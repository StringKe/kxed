// 页面锚点跳转：覆盖直达 /components#menu、左栏重复点击、分类筛选下自动展开全部与窄屏抽屉解锁后平滑定位。
;(function () {
  var CALIBRATE_WINDOW_MS = 2500
  var MAX_UNLOCK_FRAMES = 18
  var loadedAt = Date.now()
  var initialHash = ''
  var userScrolled = false
  var pendingHash = ''
  var pendingSmooth = true
  var lastPath = window.location.pathname
  var pageChanged = false

  function decodeHash(raw) {
    if (!raw || raw.charAt(0) !== '#') return ''
    var body = raw.slice(1)
    if (!body) return ''
    try {
      return decodeURIComponent(body)
    } catch (_) {
      return body
    }
  }

  function isCalmMotion() {
    return !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches)
  }

  function focusTarget(el) {
    if (!el || typeof el.focus !== 'function') return
    if (el.hasAttribute('tabindex') || el.tabIndex >= 0) {
      el.focus({ preventScroll: true })
    }
  }

  function scrollToElement(el, smooth, fromDrawer, shouldFocus) {
    var frames = 0
    function jumpNow() {
      var rect = el.getBoundingClientRect()
      var far = Math.abs(rect.top) > window.innerHeight * 2
      var useSmooth = smooth && !fromDrawer && !far && !isCalmMotion()
      el.scrollIntoView({ behavior: useSmooth ? 'smooth' : 'auto', block: 'start' })
      if (shouldFocus) focusTarget(el)
      if (fromDrawer) {
        window.setTimeout(function () {
          if (!el.isConnected) return
          var header = document.querySelector('.site-header')
          var expectedTop = (header ? header.offsetHeight : 0) + 16
          if (Math.abs(el.getBoundingClientRect().top - expectedTop) > 24) {
            el.scrollIntoView({ behavior: 'auto', block: 'start' })
          }
        }, 260)
      }
    }
    function run() {
      if (document.documentElement.hasAttribute('data-kxed-scroll-lock') && frames < MAX_UNLOCK_FRAMES) {
        frames += 1
        window.requestAnimationFrame(run)
        return
      }
      if (fromDrawer) {
        window.requestAnimationFrame(jumpNow)
      } else {
        jumpNow()
      }
    }
    if (fromDrawer || document.documentElement.hasAttribute('data-kxed-scroll-lock')) {
      window.requestAnimationFrame(run)
    } else {
      jumpNow()
    }
  }

  function revealSidebarAnchor() {
    var sidebar = document.querySelector('.site-sidebar')
    var active = sidebar && sidebar.querySelector('.site-sidebar-link[aria-current="location"]')
    if (!active) return
    var box = sidebar.getBoundingClientRect()
    var item = active.getBoundingClientRect()
    if (item.top < box.top + 24 || item.bottom > box.bottom - 24) {
      sidebar.scrollTop += item.top - box.top - box.height / 2 + item.height / 2
    }
  }

  function markTarget(id) {
    document.querySelectorAll('[data-site-target="true"]').forEach(function (node) {
      node.removeAttribute('data-site-target')
    })
    var target = id ? document.getElementById(id) : null
    if (target && target.classList.contains('site-component-card')) {
      target.setAttribute('data-site-target', 'true')
    }
    var anchorLinks = document.querySelectorAll('[data-site-anchor-target]')
    if (anchorLinks.length === 0) return
    anchorLinks.forEach(function (link) {
      if (id && link.getAttribute('data-site-anchor-target') === id) {
        link.setAttribute('aria-current', 'location')
      } else {
        link.removeAttribute('aria-current')
      }
    })
    if (id) revealSidebarAnchor()
  }

  function jumpToHash(rawHash, smooth, historyMode, fromDrawer, shouldFocus) {
    var id = decodeHash(rawHash)
    if (!id) {
      pendingHash = ''
      markTarget('')
      return false
    }
    var nextUrl = window.location.pathname + '#' + encodeURIComponent(id)
    if (historyMode === 'push') {
      if (window.location.hash !== '#' + encodeURIComponent(id) || window.location.search) {
        history.pushState(history.state, '', nextUrl)
      }
    } else if (historyMode === 'replace' && window.location.search) {
      history.replaceState(history.state, '', nextUrl)
    }
    var target = document.getElementById(id)
    if (target) {
      pendingHash = ''
      markTarget(id)
      scrollToElement(target, smooth, !!fromDrawer, !!shouldFocus)
      return true
    }
    var showAll = document.querySelector('[data-livecell-click="gallery_filter_all"]')
    if (showAll && showAll.getAttribute('data-active') !== 'true') {
      pendingHash = id
      pendingSmooth = smooth && !fromDrawer
      markTarget(id)
      showAll.click()
      return true
    }
    return false
  }

  function calibrateInitial() {
    if (!initialHash || userScrolled) return
    if (Date.now() - loadedAt > CALIBRATE_WINDOW_MS) {
      initialHash = ''
      return
    }
    var target = document.getElementById(initialHash)
    if (!target) {
      initialHash = ''
      return
    }
    var header = document.querySelector('.site-header')
    var expectedTop = (header ? header.offsetHeight : 0) + 16
    var rect = target.getBoundingClientRect()
    var scroller = document.scrollingElement || document.documentElement
    var nearBottom = window.scrollY + window.innerHeight >= scroller.scrollHeight - 4
    if (Math.abs(rect.top - expectedTop) > 24 && (!nearBottom || rect.top < 0 || rect.top > window.innerHeight * 0.6)) {
      scrollToElement(target, false, false)
    }
  }

  function stopInitialCalibration() {
    userScrolled = true
    initialHash = ''
  }

  window.addEventListener('wheel', stopInitialCalibration, { passive: true })
  window.addEventListener('touchstart', stopInitialCalibration, { passive: true })
  window.addEventListener('pointerdown', stopInitialCalibration, { passive: true })
  window.addEventListener('keydown', function (event) {
    if (
      event.key === 'ArrowDown' ||
      event.key === 'ArrowUp' ||
      event.key === 'PageDown' ||
      event.key === 'PageUp' ||
      event.key === 'Home' ||
      event.key === 'End' ||
      event.key === ' '
    ) {
      stopInitialCalibration()
    }
  })

  document.addEventListener('click', function (event) {
    if (!(event.target instanceof Element)) return
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    if (event.target.closest('.site-heading-anchor, .site-toc-link, .site-toc-mobile-link')) return
    var link = event.target.closest('a[href]')
    if (!link) return
    var href = link.getAttribute('href') || ''
    if (href.indexOf('#') < 0) return
    var url
    try {
      url = new URL(link.href, window.location.href)
    } catch (_) {
      return
    }
    if (url.origin !== window.location.origin || url.pathname !== window.location.pathname || !url.hash) return
    var id = decodeHash(url.hash)
    if (!id) return
    var hasTarget = !!document.getElementById(id)
    var canExpandGallery = !!document.querySelector('[data-livecell-click="gallery_filter_all"]')
    if (!hasTarget && !canExpandGallery) return
    var fromDrawer = !!link.closest('.kxed-drawer')
    event.preventDefault()
    stopInitialCalibration()
    jumpToHash(url.hash, true, 'push', fromDrawer, true)
  })

  window.addEventListener('hashchange', function () {
    stopInitialCalibration()
    jumpToHash(window.location.hash, true, 'none', false, true)
  })

  window.addEventListener('kxed:morph.updated', function () {
    if (pendingHash && document.getElementById(pendingHash)) {
      jumpToHash('#' + pendingHash, pendingSmooth, 'replace')
      return
    }
    if (window.location.hash) {
      markTarget(decodeHash(window.location.hash))
      calibrateInitial()
    }
  })

  window.addEventListener('kxed:page.changed', function () {
    if (window.location.pathname !== lastPath) {
      lastPath = window.location.pathname
      pageChanged = true
    }
  })

  window.addEventListener('kxed:message.received', function () {
    if (!pageChanged) return
    pageChanged = false
    if (!window.location.hash) return
    loadedAt = Date.now()
    userScrolled = false
    initialHash = decodeHash(window.location.hash)
    jumpToHash(window.location.hash, false, 'replace', false)
  })

  window.addEventListener('load', calibrateInitial)

  function ready() {
    if (!window.location.hash) return
    loadedAt = Date.now()
    userScrolled = false
    initialHash = decodeHash(window.location.hash)
    jumpToHash(window.location.hash, false, 'replace')
    window.requestAnimationFrame(calibrateInitial)
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', ready)
  else ready()
})()
