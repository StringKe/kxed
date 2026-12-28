// 桌面浏览器窗口被遮挡时 requestAnimationFrame 会被挂起，34ms 兜底让后台标签页与遮挡窗口照常推进状态。
export function nextFrame(callback: () => void) {
  if (typeof requestAnimationFrame !== 'function') {
    setTimeout(callback, 0)
    return
  }
  let done = false
  const timer = setTimeout(() => {
    if (done) return
    done = true
    callback()
  }, 34)
  requestAnimationFrame(() => {
    if (done) return
    done = true
    clearTimeout(timer)
    callback()
  })
}
