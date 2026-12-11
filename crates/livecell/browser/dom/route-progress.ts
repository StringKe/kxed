// 毫秒；取不到 CSS 时长（没有样式引擎）时按 0 处理，进度条随即撤掉。
function durationMs(name: string) {
  const value = window.getComputedStyle?.(document.documentElement).getPropertyValue(name).trim() ?? ''
  const ms = parseFloat(value) * (value.endsWith('ms') ? 1 : 1000)
  return ms > 0 ? ms : 0
}

/** 在 body 末尾放视口顶端的进度条；返回的函数先把它冻在当前进度，再补满整行、淡出并撤掉；immediate 为真时立刻移除。 */
export function showRouteProgress(): (immediate?: boolean) => void {
  if (typeof document === 'undefined' || !document.body || typeof document.createElement !== 'function') return () => {}
  // 在修改 DOM 之前先读取 CSS 时长 token，避免导航完成刚 morph 完时触发整树样式重算。
  const wait = durationMs('--kxed-duration-fast') + durationMs('--kxed-duration-mid')
  if (typeof document.body.querySelectorAll === 'function') {
    for (const stale of document.body.querySelectorAll('.kxed-route-progress:not([data-done])')) stale.remove()
  }
  const bar = document.createElement('div')
  bar.className = 'kxed-route-progress'
  bar.setAttribute('aria-hidden', 'true')
  document.body.appendChild(bar)
  let finished = false
  return (immediate = false) => {
    if (finished) return
    finished = true
    if (!bar.isConnected) return
    if (immediate) return void bar.remove()
    const scheduleRemove = () => {
      if (wait > 0) window.setTimeout(() => bar.remove(), wait)
      else bar.remove()
    }
    // 浏览器环境延后到下一帧读取当前进度并补满淡出，避免在切页 morph 同帧内强制触发整树同步回流。
    if (typeof window.requestAnimationFrame === 'function') {
      window.requestAnimationFrame(() => {
        if (!bar.isConnected) return
        const transform = window.getComputedStyle?.(bar).transform
        if (transform && transform !== 'none') bar.style.transform = transform
        bar.setAttribute('data-done', '')
        window.requestAnimationFrame(() => {
          if (bar.isConnected) bar.style.removeProperty('transform')
        })
        scheduleRemove()
      })
      return
    }
    const transform = window.getComputedStyle?.(bar).transform
    if (transform && transform !== 'none') bar.style.transform = transform
    bar.setAttribute('data-done', '')
    void bar.offsetWidth
    bar.style.removeProperty('transform')
    scheduleRemove()
  }
}
