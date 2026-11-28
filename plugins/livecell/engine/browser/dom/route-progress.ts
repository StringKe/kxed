// 毫秒；取不到 CSS 时长（没有样式引擎）时按 0 处理，进度条随即撤掉。
function durationMs(name: string) {
  const value = window.getComputedStyle?.(document.documentElement).getPropertyValue(name).trim() ?? ''
  const ms = parseFloat(value) * (value.endsWith('ms') ? 1 : 1000)
  return ms > 0 ? ms : 0
}

/** 在 body 末尾放视口顶端的进度条；返回的函数先把它冻在当前进度，再补满整行、淡出并撤掉。 */
export function showRouteProgress(): () => void {
  const bar = document.createElement('div')
  bar.className = 'kxed-route-progress'
  bar.setAttribute('aria-hidden', 'true')
  document.body.appendChild(bar)
  return () => {
    bar.style.transform = window.getComputedStyle(bar).transform
    bar.setAttribute('data-done', '')
    void bar.offsetWidth
    bar.style.removeProperty('transform')
    window.setTimeout(() => bar.remove(), durationMs('--kxed-duration-fast') + durationMs('--kxed-duration-mid'))
  }
}
