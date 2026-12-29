// Livecell 页面热力图叠加层驱动：零第三方依赖 Canvas 2D，支持点击径向热力、滚动触达色带、受控底图等比缩放、透明度控制与热点事件回传。
import type { KxedHeatmapPayload, KxedIslandContext, KxedPlugin } from '#runtime/behavior/contract'
import { clamp } from '#runtime/dom/decimal'
import { isRtl } from '#runtime/dom/direction'
import { node } from '#runtime/dom/node'
import { drawClicks, drawReach, findNearestPoint } from './heatmap-draw'

function isSafeBackdropUrl(url: string) {
  return typeof url === 'string' && !!url && ((url.startsWith('/') && !url.startsWith('//')) || url.startsWith('https://'))
}

// tokens.css 把读取的变量登记为 <color>，计算值就是 canvas 认得的颜色。
function shellColor(shell: HTMLElement, name: string, fallback: string) {
  return getComputedStyle(shell).getPropertyValue(name).trim() || fallback
}

const pointsOf = (payload: KxedHeatmapPayload) => (Array.isArray(payload.points) ? payload.points : [])
const isClickMode = (payload: KxedHeatmapPayload) => (payload.mode || 'click') === 'click'

function mountHeatmapOverlay(el: HTMLElement, initialPayload: KxedHeatmapPayload, context: KxedIslandContext) {
  const toggleInput = node('input', { type: 'checkbox', className: 'kxed-checkbox', checked: true })
  const toggleLabel = node('label', { className: 'kxed-heatmap-control-label' }, {}, toggleInput, node('span', { textContent: 'Overlay' }))

  const opacityBar = node('div', { className: 'kxed-heatmap-slider-bar' })
  const opacityThumb = node('div', { className: 'kxed-heatmap-slider-thumb' })
  const opacityTrack = node(
    'div',
    { className: 'kxed-heatmap-slider' },
    {
      role: 'slider',
      tabindex: '0',
      'aria-label': 'Opacity',
      'aria-valuemin': '10',
      'aria-valuemax': '100',
      'aria-valuenow': '85',
      'aria-valuetext': '85%',
    },
    opacityBar,
    opacityThumb,
  )
  const opacityWrap = node('div', { className: 'kxed-heatmap-control-label' }, {}, node('span', { textContent: 'Opacity' }), opacityTrack)

  const metaText = node('span', { className: 'kxed-heatmap-meta' })
  const controls = node('div', { className: 'kxed-heatmap-controls' }, {}, node('div', { className: 'kxed-heatmap-control-group' }, {}, toggleLabel, opacityWrap), metaText)

  const backdropSlot = node('div', {})
  // 画布里的数据由服务端在叠加层下方输出成数据表。
  const canvas = node('canvas', { className: 'kxed-heatmap-canvas' }, { 'aria-hidden': 'true' })
  const stage = node('div', { className: 'kxed-heatmap-stage' }, {}, backdropSlot, canvas)
  const sizer = node('div', { className: 'kxed-heatmap-sizer' }, {}, stage)
  const tooltip = node('div', { className: 'kxed-heatmap-tooltip', hidden: true })
  const viewport = node('div', { className: 'kxed-heatmap-viewport' }, {}, sizer, tooltip)
  const shell = node('div', { className: 'kxed-heatmap-shell' }, {}, controls, viewport)
  el.replaceChildren(shell)

  let payload = initialPayload ?? ({} as KxedHeatmapPayload)
  let ctx = context
  let scale = 1
  let opacity = 85
  let opacitySeeded = false
  let backdropKey = ''
  let activeDragCleanup: (() => void) | null = null
  let disposed = false

  const applyOpacity = () => {
    const percent = clamp(opacity, 10, 100)
    const ratio = ((percent - 10) / 90) * 100
    opacityTrack.setAttribute('aria-valuenow', String(percent))
    opacityTrack.setAttribute('aria-valuetext', `${percent}%`)
    opacityBar.style.width = `${ratio}%`
    opacityThumb.style.insetInlineStart = `${ratio}%`
    canvas.style.opacity = toggleInput.checked ? String(percent / 100) : '0'
  }

  const setOpacityFromClientX = (clientX: number) => {
    const rect = opacityTrack.getBoundingClientRect()
    if (!rect.width) return
    const offset = isRtl(opacityTrack) ? rect.right - clientX : clientX - rect.left
    opacity = Math.round(10 + clamp(offset / rect.width, 0, 1) * 90)
    applyOpacity()
  }

  const stageSize = () => ({ width: Math.max(1, Number(payload.viewportWidth) || 1280), height: Math.max(1, Number(payload.viewportHeight) || 720) })

  const fit = () => {
    const { width, height } = stageSize()
    scale = (viewport.clientWidth || width) / width
    stage.style.width = `${width}px`
    stage.style.height = `${height}px`
    stage.style.transform = `scale(${scale})`
    sizer.style.height = `${Math.round(height * scale)}px`
  }

  const syncBackdrop = () => {
    const backdrop = payload.backdrop ?? { kind: 'blank' }
    const key = JSON.stringify(backdrop)
    if (key === backdropKey) return
    backdropKey = key
    stage.setAttribute('data-kxed-backdrop', backdrop.kind || 'blank')
    backdropSlot.replaceChildren()
    if (backdrop.kind === 'iframe' && isSafeBackdropUrl(backdrop.src)) {
      const { src, sandbox, title } = backdrop
      backdropSlot.append(node('iframe', { className: 'kxed-heatmap-backdrop', title: title || 'Heatmap target page', src, referrerPolicy: 'no-referrer' }, { sandbox: sandbox || 'allow-same-origin' }))
    } else if (backdrop.kind === 'image' && isSafeBackdropUrl(backdrop.src)) {
      backdropSlot.append(node('img', { className: 'kxed-heatmap-backdrop', alt: backdrop.alt || 'Heatmap backdrop', src: backdrop.src }))
    }
  }

  const render = () => {
    const { width, height } = stageSize()
    const reach = payload.mode === 'reach'
    const segments = Array.isArray(payload.segments) ? payload.segments : []
    const points = pointsOf(payload)
    controls.hidden = payload.showControls === false
    // 服务端的透明度只是初始值；之后每次数据更新都重置会覆盖用户拖动过的滑条。
    if (!opacitySeeded && typeof payload.opacity === 'number') {
      opacitySeeded = true
      opacity = Math.round(clamp(payload.opacity, 0.1, 1) * 100)
    }
    syncBackdrop()
    canvas.width = width
    canvas.height = height
    canvas.setAttribute('data-kxed-interactive', payload.mode === 'click' && payload.onPointClick ? 'true' : 'false')
    const ctx2d = canvas.getContext('2d')
    if (ctx2d) {
      ctx2d.clearRect(0, 0, width, height)
      if (reach) {
        const text = shellColor(shell, '--kxed-text', 'rgba(15, 23, 42, 0.88)')
        drawReach(ctx2d, segments, width, payload.foldY, { text, border: shellColor(shell, '--kxed-border', text) })
      } else {
        drawClicks(ctx2d, points, payload.palette || 'thermal', payload.radius)
      }
    }
    metaText.textContent = `${width}x${height} · ${reach ? `reach (${segments.length})` : `click (${points.length})`}`
    applyOpacity()
    fit()
  }

  const stageCoords = (event: MouseEvent) => {
    const rect = viewport.getBoundingClientRect()
    const localX = event.clientX - rect.left
    const localY = event.clientY - rect.top
    return { x: localX / (scale || 1), y: localY / (scale || 1), localX, localY }
  }

  toggleInput.addEventListener('change', applyOpacity)
  opacityTrack.addEventListener('pointerdown', (event) => {
    if (event.button !== 0) return
    event.preventDefault()
    activeDragCleanup?.()
    opacityTrack.focus()
    const { pointerId } = event
    try {
      opacityTrack.setPointerCapture(pointerId)
    } catch {}
    setOpacityFromClientX(event.clientX)
    const move = (e: PointerEvent) => setOpacityFromClientX(e.clientX)
    const endEvents = ['pointerup', 'pointercancel', 'blur']
    let cleaned = false
    const cleanup = () => {
      if (cleaned) return
      cleaned = true
      window.removeEventListener('pointermove', move)
      for (const name of endEvents) window.removeEventListener(name, cleanup)
      opacityTrack.removeEventListener('lostpointercapture', cleanup)
      try {
        opacityTrack.releasePointerCapture(pointerId)
      } catch {}
      if (activeDragCleanup === cleanup) activeDragCleanup = null
    }
    activeDragCleanup = cleanup
    window.addEventListener('pointermove', move)
    for (const name of endEvents) window.addEventListener(name, cleanup)
    opacityTrack.addEventListener('lostpointercapture', cleanup)
  })

  opacityTrack.addEventListener('keydown', (event) => {
    const direction = isRtl(opacityTrack) ? -1 : 1
    const steps: Record<string, number> = { ArrowUp: 5, ArrowDown: -5, ArrowRight: 5 * direction, ArrowLeft: -5 * direction }
    const step = steps[event.key]
    const next = event.key === 'Home' ? 10 : event.key === 'End' ? 100 : step === undefined ? null : clamp(opacity + step, 10, 100)
    if (next === null) return
    event.preventDefault()
    opacity = next
    applyOpacity()
  })

  viewport.addEventListener('mousemove', (event) => {
    const position = stageCoords(event)
    const hit = isClickMode(payload) && toggleInput.checked ? findNearestPoint(pointsOf(payload), position.x, position.y, payload.radius) : null
    if (!hit) {
      tooltip.hidden = true
      return
    }
    const { point } = hit
    tooltip.textContent = `${point.label ? `${point.label} · ` : ''}(${Math.round(point.x)}, ${Math.round(point.y)}): ${point.count}`
    tooltip.hidden = false
    const rawLeft = position.localX + 12
    const rawTop = position.localY + 12
    const maxLeft = viewport.clientWidth > 0 ? Math.max(8, viewport.clientWidth - (tooltip.offsetWidth || 0) - 8) : rawLeft
    const maxTop = viewport.clientHeight > 0 ? Math.max(8, viewport.clientHeight - (tooltip.offsetHeight || 0) - 8) : rawTop
    tooltip.style.left = `${clamp(rawLeft, 8, maxLeft)}px`
    tooltip.style.top = `${clamp(rawTop, 8, maxTop)}px`
  })

  viewport.addEventListener('mouseleave', () => {
    tooltip.hidden = true
  })

  viewport.addEventListener('click', (event) => {
    const { onPointClick } = payload
    if (!isClickMode(payload) || !onPointClick) return
    const position = stageCoords(event)
    const hit = findNearestPoint(pointsOf(payload), position.x, position.y, payload.radius)
    if (!hit) return
    const { x, y, count, label } = hit.point
    void ctx.emit(onPointClick, { index: hit.index, x, y, count, label: label || null })
  })

  const resizeObserver = new ResizeObserver(fit)
  resizeObserver.observe(viewport)
  const redraw = () => {
    if (!disposed) render()
  }
  const themeObserver = new MutationObserver(redraw)
  themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-kxed-theme'] })
  const lifetime = new AbortController()
  window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', redraw, { signal: lifetime.signal })

  render()

  return {
    update(nextPayload: KxedHeatmapPayload, nextCtx: KxedIslandContext) {
      payload = nextPayload ?? ({} as KxedHeatmapPayload)
      ctx = nextCtx
      tooltip.hidden = true
      render()
    },
    dispose() {
      disposed = true
      activeDragCleanup?.()
      resizeObserver.disconnect()
      themeObserver.disconnect()
      lifetime.abort()
    },
  }
}

export const heatmapOverlayPlugin: KxedPlugin = {
  name: 'kxed:heatmap-overlay',
  setup: (kxed) =>
    kxed.registerIsland<ReturnType<typeof mountHeatmapOverlay>, KxedHeatmapPayload>('kxed.heatmap-overlay', {
      mount: mountHeatmapOverlay,
      update: (instance, payload, ctx) => instance.update(payload, ctx),
      unmount: (instance) => instance.dispose(),
    }),
}
