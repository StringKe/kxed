const CACHE_VERSION = 'kxed-web-ssr-solid-v1'
const ASSET_CACHE = `${CACHE_VERSION}-assets`
const SHELL_CACHE = `${CACHE_VERSION}-shell`

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(SHELL_CACHE).then((cache) => cache.addAll(['/manifest.webmanifest']).catch(() => undefined)),
  )
})

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(
          keys
            .filter((k) => !k.startsWith(CACHE_VERSION))
            .map((oldKey) => caches.delete(oldKey)),
        ),
      )
      .then(() => self.clients.claim()),
  )
})

self.addEventListener('message', (event) => {
  if (event.data && event.data.type === 'SKIP_WAITING') {
    self.skipWaiting()
  }
})

self.addEventListener('fetch', (event) => {
  const req = event.request
  if (req.method !== 'GET') return

  const url = new URL(req.url)
  if (url.origin !== self.location.origin) return

  // 1. /_rpc/* 绝不离线缓存：断网立即返回 503，交给前端 RPC 层统一处理
  if (url.pathname.startsWith('/_rpc/')) {
    event.respondWith(
      fetch(req).catch(
        () =>
          new Response(
            JSON.stringify({ code: 'unavailable', message: 'offline: rpc requires network' }),
            { status: 503, headers: { 'content-type': 'application/json; charset=utf-8' } },
          ),
      ),
    )
    return
  }

  // 2. /assets/* 内容哈希静态资源：Cache-First
  if (url.pathname.startsWith('/assets/')) {
    event.respondWith(
      caches.open(ASSET_CACHE).then(async (cache) => {
        const hit = await cache.match(req)
        if (hit) return hit
        const res = await fetch(req)
        if (res.ok) cache.put(req, res.clone())
        return res
      }),
    )
    return
  }

  // 3. SSR 文档路由：Network-First（仅成功且非 private, no-store 时保留离线回退）
  if (req.mode === 'navigate' || (req.headers.get('accept') || '').includes('text/html')) {
    event.respondWith(
      fetch(req)
        .then((res) => {
          const cc = (res.headers.get('cache-control') || '').toLowerCase()
          if (res.ok && !cc.includes('no-store')) {
            const copy = res.clone()
            caches.open(SHELL_CACHE).then((cache) => cache.put(req, copy))
          }
          return res
        })
        .catch(async () => {
          const cached = await caches.match(req)
          if (cached) return cached
          return new Response(
            '<!doctype html><html><body><h1>离线模式</h1><p>当前无法连接服务器，请恢复网络后刷新。</p></body></html>',
            { status: 503, headers: { 'content-type': 'text/html; charset=utf-8' } },
          )
        }),
    )
  }
})
