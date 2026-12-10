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
  'command-waiting': {
    title: 'Still waiting for the server',
    message: 'The action was sent, but the server has not confirmed it yet. Your input is still on the page.',
  },
  copy: {
    done: 'Copied',
    failed: 'Could not copy. Select the text and copy it by hand.',
    dismiss: 'Dismiss',
  },
}

export type NoticeName = keyof typeof NOTICE_DEFAULTS

export function noticeText<N extends NoticeName>(notice: N, from: Element | null = null): (typeof NOTICE_DEFAULTS)[N] {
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

function isZhDocument(): boolean {
  return typeof document !== 'undefined' && (document.documentElement?.lang || '').toLowerCase().startsWith('zh')
}

export interface RequestIdNoticeText {
  label: string
  copy: string
  copied: string
  format: (requestId: string) => string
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
    format: (requestId: string) => `${label}${separator}${requestId}`,
  }
}
