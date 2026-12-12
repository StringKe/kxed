import { kxedClients } from './clients'
import { PageSession } from './client/page-session'
import { createViewPatcher, KxedUiState, patchDomTree } from './dom'
import {
  affordancesPlugin,
  anchorPlugin,
  backdropGuardPlugin,
  cascaderPlugin,
  comboboxPlugin,
  copyPlugin,
  customColorTimePlugin,
  customSelectPlugin,
  customSliderNumberPlugin,
  dateRangePlugin,
  detailsFloatingPlugin,
  KxedHooks,
  localTimePlugin,
  mentionsPlugin,
  menuPlugin,
  passkeyPlugin,
  pickerKeysPlugin,
  pinMaskPlugin,
  reorderPlugin,
  tableGridPlugin,
  tableRowHighlightPlugin,
  tabsPlugin,
  tagRemovePlugin,
  tooltipPlugin,
  transferPlugin,
  treePlugin,
  uploadPlugin,
} from './extensions'

// 引导整个 runtime。局部变量不外传是有意的：alpine:init 时 session 把 client 挂到 window.$kxed，client 持有 session、session 持有 hooks，KxedUiState 则被它注册进 hooks 的闭包持有，因此整条链都可达，不需要额外保存句柄。
export function bootstrap() {
  // 幂等。runtime.js 被重复注入时第二次必须直接退出，否则一次用户操作被两套 session 各处理一遍。
  // 标记用原始值：Alpine CSP 构建把加载时 window 上的对象都当成禁止访问的全局量。
  if (window.__kxedRuntime === true) return
  window.__kxedRuntime = true
  window.Kxed = { ...window.Kxed, clients: kxedClients, viewPatcher: createViewPatcher, patchDomTree }
  const hooks = new KxedHooks()
  const session = new PageSession(hooks)
  session.start()
  session.api.use(uploadPlugin)
  for (const plugin of [
    affordancesPlugin,
    anchorPlugin,
    backdropGuardPlugin,
    comboboxPlugin,
    copyPlugin,
    customSelectPlugin,
    customColorTimePlugin,
    customSliderNumberPlugin,
    cascaderPlugin,
    pickerKeysPlugin,
    tagRemovePlugin,
    dateRangePlugin,
    detailsFloatingPlugin,
    localTimePlugin,
    mentionsPlugin,
    menuPlugin,
    passkeyPlugin,
    pinMaskPlugin,
    reorderPlugin,
    tableGridPlugin,
    tableRowHighlightPlugin,
    tabsPlugin,
    tooltipPlugin,
    transferPlugin,
    treePlugin,
  ])
    session.api.use(plugin)
  new KxedUiState(hooks).start()
}
