interface AlpineHost {
  Alpine?: object
}

interface ListenerHost {
  addEventListener: (name: string, handler: () => void, options?: AddEventListenerOptions) => void
}

// 生产页面按 Morph -> runtime -> Alpine CSP 构建加载：runtime 启动时 window.Alpine 还不存在，它注册的 alpine:init 由随后加载的 Alpine 派发。替身把 fake window 上的 Alpine 挪到这一刻再出现。
export function deferAlpine(window: AlpineHost, document: ListenerHost) {
  const alpine = { data() {}, magic() {}, ...window.Alpine }
  delete window.Alpine
  const add = document.addEventListener
  document.addEventListener = function (name, handler, options) {
    if (name !== 'alpine:init') return add.call(this, name, handler, options)
    window.Alpine = alpine
    handler()
  }
}
