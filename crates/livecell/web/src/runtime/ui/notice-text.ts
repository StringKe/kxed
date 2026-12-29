// runtime 自建提示的文案：每一项取 `from` 最近的写了 data-livecell-<提示>-<项> 的祖先，没有时取 page root，服务端 Layout 在 page root 上按 page locale 写全了这几组；都没有时用这里的英文缺省，与 engine 的 en.ftl 逐项相同。
export const NOTICE_DEFAULTS = {
  expired: {
    title: 'This page has expired',
    message: 'This page can no longer stay in sync with the server and cannot be used. Reload the page to continue.',
    action: 'Reload',
  },
  leave: {
    title: 'You have unsaved changes',
    message: 'If you leave this page, these changes will be lost.',
    stay: 'Stay on page',
    discard: 'Leave',
  },
  limit: {
    title: 'Too much to submit at once',
    message: 'This submission is larger than the server accepts in one request. Your input is still on the page. Submit fewer changes at a time.',
    dismiss: 'OK',
  },
  'command-failed': {
    title: 'The action did not complete',
    message: 'The server did not confirm this action, so your changes may not be saved. Your input is still on the page. Check your connection and try again.',
    retry: 'Retry',
    dismiss: 'Dismiss',
  },
  // 重挂期间被拒、从未发出的命令；重试与关闭沿用 command-failed 的文案。
  'command-unsent': {
    title: 'The action was not sent',
    message: 'The page was reconnecting, so this action was not sent to the server. Your input is still on the page. Try again once the page is back.',
  },
  'command-waiting': {
    title: 'Still waiting for the server',
    message: 'The action was sent, but the server has not confirmed it yet. Your input is still on the page.',
  },
  copy: {
    done: 'Copied',
    failed: 'Could not copy. Select the text and copy it by hand.',
    dismiss: 'Dismiss',
  },
  // 通知栈地标的名称。
  notifications: {
    label: 'Notifications',
  },
  'escape-blocked': {
    unsaved: 'Esc does not close this while you have unsaved changes. Use the close or cancel button.',
    locked: 'Esc does not close this dialog. Use one of its buttons.',
  },
  // 只给读屏念的结果播报。
  announce: {
    results: '%s results',
    result: '%s result',
    empty: 'No results',
    page: 'Page %s',
    'sorted-ascending': 'Sorted by %s, ascending',
    'sorted-descending': 'Sorted by %s, descending',
    moved: 'Moved to position %s',
    transferred: '%s items moved',
    'transferred-one': '%s item moved',
    errors: '%s fields need attention',
    error: '%s field needs attention',
  },
}

export type NoticeName = keyof typeof NOTICE_DEFAULTS

export function noticeText<N extends NoticeName>(notice: N, from: Element | null = null) {
  const text: Record<string, string> = { ...NOTICE_DEFAULTS[notice] }
  const root = document.querySelector<HTMLElement>('[data-livecell-page]')
  for (const item of Object.keys(text)) {
    const attribute = `data-livecell-${notice}-${item}`
    const key = attribute.slice(5).replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase())
    const value = (from?.closest<HTMLElement>(`[${attribute}]`) ?? root)?.dataset[key]
    if (value) text[item] = value
  }
  return text as (typeof NOTICE_DEFAULTS)[N]
}

function isZhDocument() {
  return typeof document !== 'undefined' && (document.documentElement?.lang || '').toLowerCase().startsWith('zh')
}

export interface RequestIdNoticeText {
  label: string
  copy: string
  copied: string
  format: (requestId: string) => string
}

export interface ConnectionNoticeText {
  offlineScent: string
  reconnected: string
  dismiss: string
}

export function connectionNoticeText(from: Element | null = null): ConnectionNoticeText {
  const root = typeof document.querySelector === 'function' ? document.querySelector<HTMLElement>('[data-livecell-page]') : null
  const zh = isZhDocument()
  const read = (attr: string, key: string) => (from?.closest?.<HTMLElement>(`[${attr}]`) ?? root)?.dataset?.[key]
  const wsCommands = root?.dataset?.livecellCommandTransport === 'websocket'
  const defaultOfflineScent = wsCommands
    ? zh
      ? '只读浏览可用，编辑草稿已本地暂存'
      : 'Read-only browsing is available; unsaved edits are backed up locally.'
    : zh
      ? '实时推送已暂停，页面操作仍可正常使用，编辑草稿已本地暂存'
      : 'Realtime updates are paused; page actions still work via HTTP and unsaved edits are backed up locally.'
  const offlineScent = read('data-livecell-offline-scent', 'livecellOfflineScent') || defaultOfflineScent
  const reconnected = read('data-livecell-reconnected-message', 'livecellReconnectedMessage') || (zh ? '连接已恢复，页面已同步' : 'Connection restored. Page is back in sync.')
  const dismiss = read('data-livecell-command-failed-dismiss', 'livecellCommandFailedDismiss') || (zh ? '关闭' : 'Dismiss')
  return { offlineScent, reconnected, dismiss }
}

export function disconnectReasonHint(detail?: { reason?: string; code?: number | null } | null) {
  if (!detail?.reason) return null
  const zh = isZhDocument()
  const code = typeof detail.code === 'number' ? detail.code : null
  switch (detail.reason) {
    case 'handshake_failed':
      return zh ? '实时连接握手失败（已自动使用 HTTP 交互）' : 'WebSocket handshake failed (using HTTP fallback).'
    case 'handshake_timeout':
    case 'probe_timeout':
    case 'command_timeout':
      return zh ? '连接超时，正在自动重连' : 'Connection timed out; reconnecting.'
    case 'server_closed':
      return code !== null ? (zh ? `服务端已关闭连接（代码 ${code}）` : `Server closed connection (code ${code}).`) : zh ? '服务端已关闭连接' : 'Server closed connection.'
    case 'exhausted':
      return zh ? '实时通道不可用，已降级为 HTTP 模式' : 'Realtime channel unavailable; degraded to HTTP mode.'
    case 'abnormal_close':
      return zh ? '连接意外中断（代码 1006）' : 'Connection dropped unexpectedly (code 1006).'
    default:
      return null
  }
}

export function optimisticRollbackText(from: Element | null = null) {
  const root = typeof document.querySelector === 'function' ? document.querySelector<HTMLElement>('[data-livecell-page]') : null
  const zh = isZhDocument()
  const read = (attr: string, key: string) => (from?.closest?.<HTMLElement>(`[${attr}]`) ?? root)?.dataset?.[key]
  return {
    title: read('data-livecell-optimistic-rollback-title', 'livecellOptimisticRollbackTitle') || (zh ? '操作未生效，已恢复原状态' : 'Action could not be completed'),
    message: read('data-livecell-optimistic-rollback-message', 'livecellOptimisticRollbackMessage') || (zh ? '服务端未确认本次变更，已自动回滚。请稍后重试。' : 'The change was reverted to its previous state. Check your connection and try again.'),
    dismiss: read('data-livecell-optimistic-rollback-dismiss', 'livecellOptimisticRollbackDismiss') || (zh ? '关闭' : 'Dismiss'),
  }
}

export function versionMismatchNoticeText(from: Element | null = null) {
  const root = typeof document.querySelector === 'function' ? document.querySelector<HTMLElement>('[data-livecell-page]') : null
  const zh = isZhDocument()
  const read = (attr: string, key: string) => (from?.closest?.<HTMLElement>(`[${attr}]`) ?? root)?.dataset?.[key]
  return {
    title: read('data-livecell-version-mismatch-title', 'livecellVersionMismatchTitle') || (zh ? '页面版本已更新' : 'Page updated'),
    message: read('data-livecell-version-mismatch-message', 'livecellVersionMismatchMessage') || (zh ? '服务端已升级，当前页面暂无法处理最新响应。您填写的内容仍保留在页面上，请刷新后继续。' : 'This page has been updated and cannot apply the latest response. Your input is still on the page. Reload to continue.'),
    action: read('data-livecell-version-mismatch-action', 'livecellVersionMismatchAction') || (zh ? '立即刷新' : 'Reload'),
    dismiss: read('data-livecell-version-mismatch-dismiss', 'livecellVersionMismatchDismiss') || (zh ? '稍后' : 'Later'),
  }
}

export function requestIdText(from: Element | null = null): RequestIdNoticeText {
  const root = document.querySelector<HTMLElement>('[data-livecell-page]')
  const zh = isZhDocument()
  const labelOverride = (from?.closest<HTMLElement>('[data-livecell-command-failed-request-id]') ?? root)?.dataset?.livecellCommandFailedRequestId
  const label = labelOverride || (zh ? '请求编号' : 'Request ID')
  const copyOverride = (from?.closest<HTMLElement>('[data-livecell-copy-action]') ?? root)?.dataset?.livecellCopyAction
  const copy = copyOverride || (zh ? '复制' : 'Copy')
  const copyNotice = noticeText('copy', from)
  const hasExplicitDone = Boolean((from?.closest<HTMLElement>('[data-livecell-copy-done]') ?? root)?.dataset?.livecellCopyDone)
  const copied = !hasExplicitDone && zh && copyNotice.done === NOTICE_DEFAULTS.copy.done ? '已复制' : copyNotice.done
  const separator = zh && !labelOverride ? '：' : ': '
  return {
    label,
    copy,
    copied,
    format: (requestId) => `${label}${separator}${requestId}`,
  }
}
