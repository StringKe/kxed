interface Switched {
  locale: string
  remount: boolean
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
  // 重挂只 morph page 根节点，<html lang> 要在这里改，读屏与断词才跟着换语言。
  document.documentElement.lang = switched.locale
  if (!switched.remount || !(await remount())) window.location.reload()
  return switched.locale
}
