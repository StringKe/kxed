import { THEME_ATTRIBUTE, THEME_STORAGE_KEY } from '#runtime/behavior/theme'

// 前端页面的配色脚本：在 <head> 里同步执行，首次绘制前写好配色。
const root = document.documentElement
const dark = window.matchMedia('(prefers-color-scheme: dark)')
let host: HTMLElement | null = null
try {
  if (window.parent !== window) host = window.parent.document.documentElement
} catch {}

function preferred() {
  try {
    const stored = window.localStorage.getItem(THEME_STORAGE_KEY)
    if (stored === 'light' || stored === 'dark') return stored
  } catch {}
  return dark.matches ? 'dark' : 'light'
}

// 嵌在后台里时以外层页面为准，后台的默认配色与手动切换都已落在那个属性上；单独打开时才自己判断。
function apply() {
  const mode = host?.getAttribute(THEME_ATTRIBUTE)
  root.setAttribute(THEME_ATTRIBUTE, mode === 'light' || mode === 'dark' ? mode : preferred())
}

apply()
dark.addEventListener('change', apply)
window.addEventListener('storage', (event) => {
  if (event.key === THEME_STORAGE_KEY || event.key === null) apply()
})
if (host) new MutationObserver(apply).observe(host, { attributes: true, attributeFilter: [THEME_ATTRIBUTE] })
