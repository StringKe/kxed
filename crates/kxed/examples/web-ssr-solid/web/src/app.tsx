import '@kxed/solid/styles.css'
import './app.css'
import { For, Show, Suspense, createSignal, onCleanup, onMount, type JSX } from 'solid-js'
import {
  PlatformProvider,
  RpcProvider,
  UpdateBanner,
  createRpcMutation,
  createRpcQuery,
  useAppUpdate,
  usePlatform,
  type KxedSsrContext,
  type Transport,
} from '@kxed/solid'

export interface NoteItem {
  id: number
  title: string
  body: string
}

export interface OverviewReply {
  appName: string
  route: string
  serverTime: string
  notes: NoteItem[]
}

export interface SaveNoteInput {
  title: string
  body: string
}

export interface SaveNoteReply {
  note: NoteItem
  totalNotes: number
}

export interface SetThemeInput {
  theme: 'light' | 'dark'
}

export interface SetThemeReply {
  theme: 'light' | 'dark'
}

export interface AppProps {
  transport: Transport
  ssrContext?: KxedSsrContext
  url?: string
  initialTheme?: 'light' | 'dark'
}

const ALLOWED_SUBAPP_PROCS = new Set(['demo.overview'])

function DemoWorkspace(props: { ssrContext?: KxedSsrContext; initialTheme: 'light' | 'dark'; url: string }): JSX.Element {
  const platform = usePlatform()
  const update = useAppUpdate()
  const [theme, setTheme] = createSignal<'light' | 'dark'>(props.initialTheme)
  const [draftTitle, setDraftTitle] = createSignal('')
  const [draftBody, setDraftBody] = createSignal('')
  const [statusMsg, setStatusMsg] = createSignal('')
  const [hydrated, setHydrated] = createSignal(false)
  const [swState, setSwState] = createSignal<'idle' | 'active' | 'unsupported'>('idle')

  const routePath = () => {
    try {
      return new URL(props.url, 'http://localhost').pathname
    } catch {
      return '/'
    }
  }

  const overview = createRpcQuery<{ route: string }, OverviewReply>({
    name: 'demo.overview',
    input: () => ({ route: routePath() }),
  })

  const saveNote = createRpcMutation<SaveNoteInput, SaveNoteReply>({
    name: 'demo.save_note',
    onSuccess: (res) => {
      setDraftTitle('')
      setDraftBody('')
      setStatusMsg(`已保存笔记 #${res.note.id}（共 ${res.totalNotes} 条）`)
      void overview.refetch()
    },
    onError: (err) => {
      setStatusMsg(`保存失败: ${err instanceof Error ? err.message : String(err)}`)
    },
  })

  const switchTheme = createRpcMutation<SetThemeInput, SetThemeReply>({
    name: 'demo.set_theme',
    onSuccess: (res) => {
      setTheme(res.theme)
      if (typeof document !== 'undefined') {
        document.documentElement.dataset.theme = res.theme
        document.cookie = `theme=${res.theme}; Path=/; SameSite=Lax; Max-Age=2592000`
      }
      setStatusMsg(`已切换主题为 ${res.theme} 并写入 Cookie，下次 SSR 首屏零闪屏`)
    },
  })

  let subappFrame: HTMLIFrameElement | undefined
  let activeSubAppPort: MessagePort | undefined

  onCleanup(() => {
    activeSubAppPort?.close()
    activeSubAppPort = undefined
  })

  onMount(() => {
    setHydrated(true)
    if (typeof document !== 'undefined') {
      document.documentElement.dataset.theme = theme()
    }
    if (typeof navigator !== 'undefined' && 'serviceWorker' in navigator) {
      navigator.serviceWorker
        .register('/sw.js', { scope: '/' })
        .then(() => setSwState('active'))
        .catch(() => setSwState('idle'))
    } else {
      setSwState('unsupported')
    }
    const onSubAppHandshake = (event: MessageEvent) => {
      if (!subappFrame?.contentWindow || event.source !== subappFrame.contentWindow) return
      const data = event.data as { channel?: string; type?: string } | undefined
      if (data?.channel === 'kxed_sub_rpc' && data?.type === 'handshake_init') {
        setupSubAppChannel()
      }
    }
    window.addEventListener('message', onSubAppHandshake)
    onCleanup(() => window.removeEventListener('message', onSubAppHandshake))
  })

  const setupSubAppChannel = () => {
    if (!subappFrame?.contentWindow || typeof MessageChannel === 'undefined') return
    activeSubAppPort?.close()
    const channel = new MessageChannel()
    activeSubAppPort = channel.port1
    channel.port1.onmessage = async (event) => {
      const msg = event.data
      if (!msg || msg.channel !== 'kxed_sub_rpc' || msg.type !== 'call') return
      if (!ALLOWED_SUBAPP_PROCS.has(msg.name)) {
        channel.port1.postMessage({
          channel: 'kxed_sub_rpc',
          type: 'reject',
          callId: msg.callId,
          status: 403,
          error: { code: 'subapp_permission_denied', message: `procedure ${msg.name} is not allowed` },
        })
        return
      }
      try {
        const res = await fetch(`/_rpc/${msg.name}`, {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(msg.input ?? null),
        })
        const payload = await res.json()
        channel.port1.postMessage({
          channel: 'kxed_sub_rpc',
          type: 'resolve',
          callId: msg.callId,
          result: payload,
        })
      } catch (err) {
        channel.port1.postMessage({
          channel: 'kxed_sub_rpc',
          type: 'reject',
          callId: msg.callId,
          status: 503,
          error: { code: 'unavailable', message: String(err) },
        })
      }
    }
    channel.port1.start()
    // sandbox="allow-scripts"（无 allow-same-origin）在 iframe 内产生不透明 "null" origin，
    // targetOrigin 须使用 '*' 并由子应用严格校验 event.source === window.parent 且 event.origin === referrer origin。
    subappFrame.contentWindow.postMessage(
      { channel: 'kxed_sub_rpc', type: 'host_init', appId: 'notes-widget' },
      '*',
      [channel.port2],
    )
  }

  const nextTheme = (): 'light' | 'dark' => (theme() === 'dark' ? 'light' : 'dark')
  const sitePluginData = () =>
    (props.ssrContext?.plugins?.siteDemo as { badge?: string; renderedAt?: string } | undefined) ?? {}

  return (
    <main class="shell" data-hydrated={hydrated() ? 'true' : 'false'} data-platform={platform.info.kind}>
      <section class="card">
        <div class="row" style={{ 'justify-content': 'space-between' }}>
          <div>
            <h1 style={{ margin: '0 0 4px' }}>kxed Web SSR · SolidJS + PWA</h1>
            <p class="muted" style={{ margin: 0 }}>
              宿主: {platform.info.kind} · 语言: {props.ssrContext?.locale ?? 'zh-CN'} · 水合:{' '}
              <strong id="hydration-flag">{hydrated() ? '已水合' : '仅 SSR 首屏'}</strong>
            </p>
          </div>
          <div class="row">
            <button
              id="btn-theme"
              class="secondary"
              type="button"
              onClick={() => void switchTheme.mutate({ theme: nextTheme() })}
            >
              切换主题（当前 {theme()}）
            </button>
          </div>
        </div>
        <p class="muted" style={{ 'margin-top': '10px', 'margin-bottom': 0 }}>
          插件注入 (`SsrContributor`): {sitePluginData().badge ?? 'server'} · traceId:{' '}
          <code>{props.ssrContext?.traceId ?? 'n/a'}</code> · SW 状态: <code>{swState()}</code>
        </p>
      </section>

      <section class="card">
        <h2 style={{ margin: '0 0 10px', 'font-size': '18px' }}>首屏脱水 RPC 查询（demo.overview）</h2>
        <Suspense fallback={<p class="muted">加载中...</p>}>
          <Show
            when={!overview.error()}
            fallback={<p class="muted">离线冒烟/无后端数据预览模式</p>}
          >
            <p class="muted" style={{ margin: '0 0 10px' }}>
              服务时间: <code>{overview.data()?.serverTime ?? '-'}</code> · 路由:{' '}
              <code>{overview.data()?.route ?? routePath()}</code>
            </p>
            <ul class="notes-list">
              <For each={overview.data()?.notes ?? []}>
                {(note) => (
                  <li>
                    <strong>#{note.id} {note.title}</strong>
                    <div class="muted">{note.body}</div>
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </Suspense>

        <form
          class="row"
          style={{ 'margin-top': '12px' }}
          onSubmit={(e) => {
            e.preventDefault()
            if (!draftTitle().trim() || !draftBody().trim()) return
            void saveNote.mutate({ title: draftTitle().trim(), body: draftBody().trim() })
          }}
        >
          <input
            id="note-title"
            type="text"
            placeholder="输入标题（水合期间保留输入）"
            value={draftTitle()}
            onInput={(e) => setDraftTitle(e.currentTarget.value)}
          />
          <input
            id="note-body"
            type="text"
            placeholder="输入内容"
            value={draftBody()}
            onInput={(e) => setDraftBody(e.currentTarget.value)}
          />
          <button id="btn-save" class="primary" type="submit" disabled={saveNote.pending()}>
            保存笔记
          </button>
        </form>
        <Show when={statusMsg()}>
          <p id="status-msg" class="muted" style={{ 'margin-bottom': 0 }}>
            {statusMsg()}
          </p>
        </Show>
      </section>

      <section class="card">
        <h2 style={{ margin: '0 0 8px', 'font-size': '18px' }}>沙箱 iframe 子应用桥接（ACL 隔离）</h2>
        <p class="muted" style={{ margin: '0 0 10px' }}>
          子应用运行在 <code>sandbox="allow-scripts"</code>（独立 null origin），仅经宿主 <code>MessageChannel</code> 允许调用{' '}
          <code>demo.overview</code>，越权写操作会被宿主拦截并返回 403。
        </p>
        <iframe
          ref={subappFrame}
          class="subapp-frame"
          sandbox="allow-scripts"
          src="/subapp.html"
          title="沙箱子应用示例"
          onLoad={setupSubAppChannel}
        />
      </section>

      <UpdateBanner update={update} />
    </main>
  )
}

export function App(props: AppProps): JSX.Element {
  return (
    <PlatformProvider>
      <RpcProvider
        transport={props.transport}
        scope={{
          tenant: props.ssrContext?.tenant,
          viewerId: props.ssrContext?.viewer?.id,
          buildId: props.ssrContext?.buildId,
        }}
      >
        <DemoWorkspace
          ssrContext={props.ssrContext}
          initialTheme={props.initialTheme ?? 'light'}
          url={props.url ?? '/'}
        />
      </RpcProvider>
    </PlatformProvider>
  )
}
