// kxed.dev 的全局搜索弹窗：开合焦点管理、键盘上下移动自动滚入可视区、空态推荐直达与关键词高亮。
;(function () {
  var returnFocus = null
  var suggestIdx = -1
  var openedAt = null

  function typing(target) {
    if (!(target instanceof Element)) return false
    return target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]') !== null
  }

  function dialogEl() {
    return document.querySelector('.site-search-dialog')
  }

  function inputEl() {
    return document.querySelector('.site-search-dialog input[type=search]')
  }

  function searchOpen() {
    return document.querySelector('.site-search-overlay') !== null && document.documentElement.classList.contains('site-search-locked')
  }

  function focusInput(tries, select) {
    if (!searchOpen()) return
    var input = inputEl()
    if (input && window.getComputedStyle(input).visibility === 'visible') {
      input.focus()
      if (select) input.select()
      if (document.activeElement === input) return
    }
    if (tries > 0) window.setTimeout(function () { focusInput(tries - 1, select) }, 16)
  }

  function suggestLinks() {
    var box = document.querySelector('.site-search-suggest')
    if (!box || box.getClientRects().length === 0) return []
    return Array.prototype.slice.call(box.querySelectorAll('.site-search-suggest-link'))
  }

  function focusables() {
    var dialog = dialogEl()
    if (!dialog) return []
    var selector = 'a[href], button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])'
    return Array.prototype.slice.call(dialog.querySelectorAll(selector)).filter(function (el) {
      return el.getClientRects().length > 0 && window.getComputedStyle(el).visibility !== 'hidden'
    })
  }

  function trapTab(event) {
    var els = focusables()
    if (els.length === 0) {
      event.preventDefault()
      return
    }
    var first = els[0]
    var last = els[els.length - 1]
    var idx = els.indexOf(document.activeElement)
    if (event.shiftKey && idx <= 0) {
      event.preventDefault()
      last.focus()
    } else if (!event.shiftKey && (idx === -1 || idx === els.length - 1)) {
      event.preventDefault()
      first.focus()
    }
  }

  function setSuggestActive(index) {
    var links = suggestLinks()
    links.forEach(function (link, idx) {
      if (idx === index) {
        link.setAttribute('data-site-active', 'true')
        link.scrollIntoView({ block: 'nearest' })
      } else {
        link.removeAttribute('data-site-active')
      }
    })
  }

  function syncActiveScroll() {
    window.setTimeout(function () {
      var active = document.querySelector('.site-search-dialog .kxed-global-search-result[data-kxed-active="true"]')
      if (active) active.scrollIntoView({ block: 'nearest' })
    }, 0)
  }

  function siteSearch() {
    return {
      show: function () {
        if (searchOpen()) return
        returnFocus = document.activeElement
        openedAt = pageLocation()
        document.documentElement.classList.add('site-search-locked')
        this.$nextTick(function () {
          focusInput(40, true)
          highlightResults()
        })
      },
      hide: function () {
        closeSearch(true)
      },
      hotkey: function (event) {
        var open = searchOpen()
        if (open && event.key === 'Tab') {
          var dialog = dialogEl()
          if (!dialog || !dialog.contains(document.activeElement)) trapTab(event)
          return
        }
        var key = typeof event.key === 'string' ? event.key.toLowerCase() : ''
        if (key === 'escape' && open) {
          event.preventDefault()
          this.hide()
        } else if (key === 'k' && (event.metaKey || event.ctrlKey)) {
          event.preventDefault()
          if (open) this.hide()
          else this.show()
        } else if (key === '/' && !open && !typing(event.target)) {
          event.preventDefault()
          this.show()
        }
      },
      dialogKey: function (event) {
        if (!searchOpen()) return
        if (event.key === 'Tab') {
          trapTab(event)
          return
        }
        if (event.key === 'Escape') {
          event.preventDefault()
          event.stopPropagation()
          this.hide()
          return
        }
        var input = inputEl()
        var hasResults = document.querySelectorAll('.site-search-dialog .kxed-global-search-result').length > 0
        var emptyMode = !input || !input.value.trim() || !hasResults
        if (emptyMode) {
          var links = suggestLinks()
          if (links.length === 0) return
          if (event.key === 'ArrowDown') {
            event.preventDefault()
            event.stopPropagation()
            suggestIdx = Math.min(suggestIdx + 1, links.length - 1)
            setSuggestActive(suggestIdx)
          } else if (event.key === 'ArrowUp') {
            event.preventDefault()
            event.stopPropagation()
            suggestIdx = Math.max(suggestIdx - 1, -1)
            setSuggestActive(suggestIdx)
          } else if (event.key === 'Enter' && suggestIdx >= 0 && links[suggestIdx]) {
            event.preventDefault()
            event.stopPropagation()
            links[suggestIdx].click()
          }
          return
        }
        suggestIdx = -1
        setSuggestActive(-1)
        if (event.key === 'ArrowDown' || event.key === 'ArrowUp') syncActiveScroll()
      },
      fillChip: function (event) {
        var btn = event.currentTarget
        var term = btn && btn.getAttribute('data-site-query')
        var input = inputEl()
        if (!term || !input) return
        suggestIdx = -1
        setSuggestActive(-1)
        input.value = term
        input.focus()
        input.dispatchEvent(new Event('input', { bubbles: true }))
      },
      pick: function (event) {
        if (event.target instanceof Element && event.target.closest('a[href]')) this.hide()
      },
    }
  }

  function pageLocation() {
    return window.location.pathname + window.location.search
  }

  function closeSearch(restoreFocus) {
    if (openedAt === null) return
    var dialog = dialogEl()
    var focused = document.activeElement
    suggestIdx = -1
    setSuggestActive(-1)
    openedAt = null
    document.documentElement.classList.remove('site-search-locked')
    var anchor = returnFocus instanceof HTMLElement && returnFocus.isConnected && returnFocus !== document.body
      ? returnFocus : document.querySelector('button.site-search-trigger')
    if (restoreFocus && anchor instanceof HTMLElement) {
      anchor.focus()
    } else if (focused instanceof HTMLElement && dialog && dialog.contains(focused)) {
      focused.blur()
    }
    returnFocus = null
  }

  document.addEventListener('alpine:init', function () {
    window.Alpine.data('siteSearch', siteSearch)
  })

  function highlightResults() {
    var input = inputEl()
    var words = input ? input.value.toLowerCase().split(/\s+/).filter(Boolean) : []
    if (words.length === 0) return
    var nodes = document.querySelectorAll('.site-search-dialog .kxed-global-search-result-title, .site-search-dialog .kxed-global-search-result-description')
    for (var index = 0; index < nodes.length; index += 1) mark(nodes[index], words)
  }

  function mark(node, words) {
    if (node.querySelector('mark')) return
    var text = node.textContent || ''
    var lower = text.toLowerCase()
    var ranges = []
    words.forEach(function (word) {
      for (var at = lower.indexOf(word); at !== -1; at = lower.indexOf(word, at + word.length)) ranges.push([at, at + word.length])
    })
    if (ranges.length === 0) return
    ranges.sort(function (a, b) { return a[0] - b[0] })
    var fragment = document.createDocumentFragment()
    var cursor = 0
    ranges.forEach(function (range) {
      if (range[0] < cursor) return
      fragment.appendChild(document.createTextNode(text.slice(cursor, range[0])))
      var hit = document.createElement('mark')
      hit.className = 'site-search-mark'
      hit.textContent = text.slice(range[0], range[1])
      fragment.appendChild(hit)
      cursor = range[1]
    })
    fragment.appendChild(document.createTextNode(text.slice(cursor)))
    node.replaceChildren(fragment)
  }

  // 匿名缓存首屏首次挂载也会更换 page ID。只有 URL 变化才结束搜索。
  function syncPage() {
    if (openedAt !== null && openedAt !== pageLocation()) closeSearch(false)
  }

  window.addEventListener('popstate', syncPage)
  window.addEventListener('kxed:message.received', function () {
    syncPage()
    if (searchOpen()) highlightResults()
  })
  window.addEventListener('kxed:morph.updated', function () {
    if (!searchOpen()) return
    var dialog = dialogEl()
    var panel = dialog && dialog.querySelector('.kxed-global-search-panel')
    if (panel && panel.children.length > 0 && panel.style.display === 'none') panel.style.display = ''
    if (document.activeElement === document.body) focusInput(5, false)
    highlightResults()
  })
})()
