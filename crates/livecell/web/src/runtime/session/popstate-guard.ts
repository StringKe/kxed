// 浏览器后退、前进到另一条历史记录时，有未保存修改先确认；在 page-session 的 popstate 导航之前截住。
export interface PopstateGuard {
  /** 重记当前地址：站内导航完成与每次输入时调用，地址可能被筛选等流程用 replaceState 改过。 */
  sync(): void
}

export function guardPopstate(unsaved: () => boolean, ask: (leave: () => void) => void): PopstateGuard {
  let href = window.location.href
  const sync = () => {
    href = window.location.href
  }
  window.addEventListener(
    'popstate',
    (event) => {
      if (!unsaved()) return sync()
      event.stopImmediatePropagation()
      // 地址已经变了，先把历史推回表单页；选择离开再后退一步，由正常的 popstate 导航接手。
      window.history.pushState(null, '', href)
      ask(() => window.history.back())
    },
    true,
  )
  return { sync }
}
