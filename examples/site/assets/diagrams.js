// kxed.dev 的文档图示：页面里有 mermaid 块时才按需加载，按高对比度明暗配色渲染 SVG，并提供可缩放拖拽的全屏检视视窗。
;(function () {
  var SOURCE = '/vendor/mermaid.min.js'
  var cache = new Map()
  var failed = new Set()
  var loading = null
  var counter = 0
  var READABLE = 0.85

  function theme() {
    var mode = document.documentElement.getAttribute('data-kxed-theme')
    var dark = mode === 'dark' || (mode !== 'light' && window.matchMedia('(prefers-color-scheme: dark)').matches)
    return dark ? 'dark' : 'default'
  }

  function load() {
    if (window.mermaid) return Promise.resolve(window.mermaid)
    if (!loading) {
      loading = new Promise(function (resolve, reject) {
        var script = document.createElement('script')
        script.src = SOURCE
        script.onload = function () { resolve(window.mermaid) }
        script.onerror = function () {
          loading = null
          reject(new Error('mermaid failed to load'))
        }
        document.head.appendChild(script)
      })
    }
    return loading
  }

  function token(name) {
    return window.getComputedStyle(document.documentElement).getPropertyValue(name).trim()
  }

  // 明暗两套高对比度配色：深色下用高亮文字、清晰浅灰连线与浅蓝节点描边，避免暗底暗线糊在一起。
  function variables(mode) {
    var dark = mode === 'dark'
    var text = token(dark ? '--kxed-white' : '--kxed-gray-9')
    var canvas = token(dark ? '--kxed-dark-6' : '--kxed-white')
    var group = token(dark ? '--kxed-dark-7' : '--kxed-gray-0')
    var line = token(dark ? '--kxed-dark-1' : '--kxed-gray-7')
    var node = token(dark ? '--kxed-dark-5' : '--kxed-blue-0')
    var edge = token(dark ? '--kxed-blue-4' : '--kxed-blue-7')
    var border = token(dark ? '--kxed-dark-2' : '--kxed-gray-5')
    return {
      background: canvas,
      darkMode: dark,
      fontFamily: window.getComputedStyle(document.body).fontFamily,
      primaryColor: node,
      primaryBorderColor: edge,
      primaryTextColor: text,
      secondaryColor: group,
      tertiaryColor: group,
      textColor: text,
      lineColor: line,
      clusterBkg: group,
      clusterBorder: border,
      edgeLabelBackground: canvas,
      noteBkgColor: group,
      noteTextColor: text,
      noteBorderColor: border,
      actorBkg: node,
      actorBorder: edge,
      actorTextColor: text,
      actorLineColor: line,
      signalColor: line,
      signalTextColor: text,
      labelBoxBkgColor: group,
      labelBoxBorderColor: border,
      labelTextColor: text,
      loopTextColor: text,
      sequenceNumberColor: text,
    }
  }

  function draw(source, mode) {
    return load().then(function (mermaid) {
      mermaid.initialize({
        startOnLoad: false,
        securityLevel: 'strict',
        theme: 'base',
        themeVariables: variables(mode),
        fontFamily: window.getComputedStyle(document.body).fontFamily,
        flowchart: { useMaxWidth: false, htmlLabels: true, wrappingWidth: 320, rankSpacing: 34, nodeSpacing: 30, subGraphTitleMargin: { top: 8, bottom: 18 } },
        sequence: { useMaxWidth: false, wrap: false },
      })
      counter += 1
      return mermaid.render('site-mermaid-' + counter, source)
    })
  }

  var resizer = typeof ResizeObserver === 'function' ? new ResizeObserver(function (entries) {
    entries.forEach(function (entry) { fit(entry.target) })
  }) : null

  function fit(block) {
    var svg = block.querySelector('svg')
    var box = svg && svg.viewBox && svg.viewBox.baseVal
    if (!box || !box.width || block.clientWidth === 0) return
    var pad = 32
    var avail = Math.max(120, block.clientWidth - pad)
    var scale = Math.min(1, avail / box.width)
    svg.style.maxWidth = 'none'
    svg.setAttribute('width', String(Math.floor(box.width * scale)))
    svg.setAttribute('height', String(Math.floor(box.height * scale)))
    var frame = block.closest('.site-diagram')
    if (!frame) return
    var shrunk = scale < READABLE
    frame.setAttribute('data-shrunk', String(shrunk))
    var label = frame.querySelector('.site-diagram-zoom-text')
    if (label) label.textContent = shrunk ? '放大检视 (' + Math.round(scale * 100) + '%)' : '放大检视'
  }

  function makeBtn(text, aria, onClick) {
    var btn = document.createElement('button')
    btn.type = 'button'
    btn.className = 'site-diagram-view-btn'
    btn.textContent = text
    btn.setAttribute('aria-label', aria)
    btn.addEventListener('click', onClick)
    return btn
  }

  function openViewer(frame) {
    var svg = frame.querySelector('.site-mermaid svg')
    var box = svg && svg.viewBox && svg.viewBox.baseVal
    if (!box || !box.width) return
    var zoom = 1
    var view = document.createElement('dialog')
    view.className = 'site-diagram-view'
    view.setAttribute('aria-label', '架构图放大检视')
    var bar = document.createElement('div')
    bar.className = 'site-diagram-view-bar'
    var hint = document.createElement('span')
    hint.textContent = '鼠标拖拽可平移画布，触屏可直接滑动，支持滚轮或按钮缩放，按 Esc 关闭'
    var scaleReadout = document.createElement('span')
    scaleReadout.className = 'site-diagram-view-scale'
    var body = document.createElement('div')
    body.className = 'site-diagram-view-body'
    var copy = svg.cloneNode(true)
    body.appendChild(copy)

    function setZoom(next) {
      zoom = Math.max(0.4, Math.min(3, Math.round(next * 100) / 100))
      copy.setAttribute('width', String(Math.round(box.width * zoom)))
      copy.setAttribute('height', String(Math.round(box.height * zoom)))
      scaleReadout.textContent = Math.round(zoom * 100) + '%'
    }

    function fitModal() {
      var w = Math.max(200, body.clientWidth - 48)
      var h = Math.max(160, body.clientHeight - 48)
      setZoom(Math.min(1.5, w / box.width, h / box.height))
    }

    var tools = document.createElement('div')
    tools.className = 'site-diagram-view-tools'
    var close = document.createElement('button')
    close.type = 'button'
    close.className = 'site-diagram-view-close'
    close.textContent = '关闭'
    close.addEventListener('click', function () { view.close() })
    tools.append(
      makeBtn('-', '缩小', function () { setZoom(zoom - 0.2) }),
      scaleReadout,
      makeBtn('+', '放大', function () { setZoom(zoom + 0.2) }),
      makeBtn('1:1', '原始尺寸', function () { setZoom(1) }),
      makeBtn('适应窗口', '适应窗口大小', fitModal),
      close,
    )
    bar.append(hint, tools)
    view.append(bar, body)

    var drag = null
    body.addEventListener('pointerdown', function (e) {
      if (e.pointerType !== 'mouse' || e.button !== 0) return
      drag = { x: e.clientX, y: e.clientY, left: body.scrollLeft, top: body.scrollTop }
      body.setAttribute('data-dragging', 'true')
      body.setPointerCapture(e.pointerId)
    })
    body.addEventListener('pointermove', function (e) {
      if (!drag) return
      body.scrollLeft = drag.left - (e.clientX - drag.x)
      body.scrollTop = drag.top - (e.clientY - drag.y)
    })
    function endDrag() {
      drag = null
      body.removeAttribute('data-dragging')
    }
    body.addEventListener('pointerup', endDrag)
    body.addEventListener('pointercancel', endDrag)
    body.addEventListener('wheel', function (e) {
      if (!e.ctrlKey && !e.metaKey) return
      e.preventDefault()
      setZoom(zoom + (e.deltaY < 0 ? 0.15 : -0.15))
    }, { passive: false })

    view.addEventListener('click', function (e) {
      if (e.target === view) view.close()
    })
    view.addEventListener('keydown', function (e) {
      if (e.key === '+' || e.key === '=') setZoom(zoom + 0.2)
      else if (e.key === '-') setZoom(zoom - 0.2)
      else if (e.key === '0') setZoom(1)
    })
    view.addEventListener('close', function () { view.remove() })
    document.body.appendChild(view)
    view.showModal()
    setZoom(1)
  }

  document.addEventListener('click', function (event) {
    var target = event.target instanceof Element ? event.target : null
    if (!target) return
    var zoomBtn = target.closest('.site-diagram-zoom')
    if (zoomBtn) {
      var holder = zoomBtn.closest('.site-diagram')
      if (holder) openViewer(holder)
      return
    }
    var shrunkCanvas = target.closest('.site-diagram[data-shrunk="true"] .site-mermaid')
    if (shrunkCanvas) openViewer(shrunkCanvas.closest('.site-diagram'))
  })

  function apply(block, mode, svg) {
    block.innerHTML = svg
    block.setAttribute('data-drawn', mode)
    fit(block)
    if (resizer) resizer.observe(block)
  }

  function sync() {
    var blocks = document.querySelectorAll('.site-mermaid')
    if (blocks.length === 0) return
    var mode = theme()
    blocks.forEach(function (block) {
      var source = block.getAttribute('data-source') || ''
      var key = mode + '\n' + source
      if (block.getAttribute('data-drawn') === mode && block.querySelector('svg')) return
      if (cache.has(key)) {
        apply(block, mode, cache.get(key))
      } else if (!failed.has(key) && !block.hasAttribute('data-drawing')) {
        block.setAttribute('data-drawing', mode)
        draw(source, mode).then(
          function (result) {
            cache.set(key, result.svg)
            block.removeAttribute('data-drawing')
            sync()
          },
          function () {
            failed.add(key)
            block.removeAttribute('data-drawing')
          },
        )
      }
    })
  }

  var observer = new MutationObserver(sync)
  function start() {
    observer.observe(document.body, { childList: true, subtree: true })
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-kxed-theme'] })
    window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', sync)
    sync()
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start)
  else start()
})()
