// 组件方法从节点的 data-* 读文案与检索串，Alpine 跟踪不到节点。
// 服务端补丁只改这些属性时（原地切换界面语言、选项改名）指令文本不变，要靠回调推高版本号让绑定重算。
export function watchAttributes(root: Element, names: string[], changed: () => void): MutationObserver {
  const observer = new MutationObserver(changed)
  observer.observe(root, { subtree: true, attributeFilter: names })
  return observer
}
