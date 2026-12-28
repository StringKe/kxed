import type { ComponentBundleDeclaration } from '#runtime/transport/asset-registry'

// 声明编进 runtime.js：要处理的正是脚本包加载失败，失败的包没有机会声明自己。
// 组件按顺序归给第一个匹配的包，sdui-components 收下其余全部 kxed 组件，必须排在最后。
export const COMPONENT_BUNDLES: readonly ComponentBundleDeclaration[] = [
  {
    name: 'form-widgets',
    components: /^kxed(Picker|TagsInput)\b/,
    carriers: '[data-livecell-mask], [data-livecell-pin]',
    syncCarriers: () => window.Kxed?.syncCarriers,
  },
  { name: 'richtext', components: /^kxedRichtext\b/ },
  {
    name: 'sdui-components',
    components: /^kxed/,
    widgets: '[data-livecell-date-range],[data-livecell-custom-select],[data-livecell-color-picker],[data-livecell-date-picker],[data-livecell-time-picker],.kxed-select-panel,.kxed-tree-select',
    carriers: 'input[data-kxed-range-part]:read-write',
    syncCarriers: () => window.Kxed?.syncDateRanges,
  },
]
