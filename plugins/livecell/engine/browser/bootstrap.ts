import { PageSession } from './client/page-session'
import { KxedUiState } from './dom'
import { anchorPlugin, cascaderPlugin, comboboxPlugin, dateRangePlugin, KxedHooks, mentionsPlugin, menuPlugin, pinMaskPlugin, transferPlugin, treePlugin, uploadPlugin } from './extensions'

// 引导整个 runtime。局部变量不外传是有意的：session.start() 会把 client 挂到
// window.$kxed，client 持有 session、session 持有 hooks，KxedUiState 则被它注册进
// hooks 的闭包持有，因此整条链都可达，不需要额外保存句柄。
export function bootstrap() {
  // 幂等。runtime.js 被重复注入时第二次必须直接退出：否则两套 session 会各自在
  // document 上注册同一批监听，一次用户操作被处理两遍，命令也发两遍。
  if (window.$kxed) return
  const hooks = new KxedHooks()
  const session = new PageSession(hooks)
  session.start()
  session.api.use(uploadPlugin)
  for (const plugin of [anchorPlugin, comboboxPlugin, cascaderPlugin, dateRangePlugin, mentionsPlugin, menuPlugin, pinMaskPlugin, transferPlugin, treePlugin]) session.api.use(plugin)
  new KxedUiState(hooks).start()
}
