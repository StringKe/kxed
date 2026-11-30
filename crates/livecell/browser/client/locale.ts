interface Switched {
  locale: string
  dir?: 'ltr' | 'rtl'
  remount: boolean
  notices?: Record<string, string>
}

// 切换界面语言：服务端只接受可协商的语言并写入 kxed_locale cookie，页面随后按新 cookie 重新协商。
// 服务端开启 recovery 时原地重挂保留表单态；未开启或重挂失败时整页重新加载。
export async function switchLocale(endpoint: string, locale: string, remount: () => Promise<boolean>): Promise<string> {
  const response = await fetch(`${endpoint.replace(/\/+$/, '')}/locale`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ locale }),
  })
  if (!response.ok) throw new Error(`Livecell locale switch rejected with HTTP ${response.status}`)
  const switched = (await response.json()) as Switched
  // 重挂只 morph page region，<html lang>、<html dir> 与 page root 上的提示文案要在这里换成新语言。
  document.documentElement.lang = switched.locale
  if (switched.dir) document.documentElement.dir = switched.dir
  if (!switched.remount || !(await remount())) {
    window.location.reload()
    return switched.locale
  }
  const root = document.querySelector<HTMLElement>('[data-livecell-page]')
  for (const [name, text] of Object.entries(switched.notices ?? {})) root?.setAttribute(`data-livecell-${name}`, text)
  return switched.locale
}
