import type { Jodit } from './loader'

// 藏着时 Jodit 量到的尺寸是 0，写给编辑区正文的最小高度因此偏大，CSS 够不到 iframe 里面；显示出来时让它重算。
// 重算会改被观察容器的高度，放到下一帧做，否则浏览器向 window 报 ResizeObserver loop 错误。
export function sizeWhenShown(jodit: Jodit) {
  let hidden = true
  const observer = new ResizeObserver(() => {
    const height = jodit.container.offsetHeight
    if (hidden && height)
      requestAnimationFrame(() => {
        if (!jodit.isDestructed) jodit.e.fire('resize')
      })
    hidden = !height
  })
  observer.observe(jodit.container)
  jodit.e.on('beforeDestruct', () => observer.disconnect())
}

// Jodit 只有一个 direction，同时管正文与界面。它留给正文、占位文字与缩进，工具栏和状态栏改回字段界面的方向；弹层与对话框是用到时才建的，方向在 richtext-theme.css 里。
export function faceInterface(jodit: Jodit, host: HTMLElement) {
  const { direction } = getComputedStyle(host)
  jodit.container.dir = direction
  jodit.container.style.direction = direction
  jodit.toolbar.setDirection(direction)
}

// height 为 auto 时 Jodit 关掉正文的滚动条，靠编辑器跟着正文长高；到了 maxHeight 或全屏时长不动，正文要自己滚。
export function scrollWhenCapped(jodit: Jodit) {
  if (jodit.o.height !== 'auto' || !jodit.iframe) return
  const apply = () => (jodit.ed.documentElement.style.overflowY = jodit.o.maxHeight !== 'auto' || jodit.isFullSize ? 'auto' : 'hidden')
  apply()
  jodit.e.on('toggleFullSize', apply)
}
