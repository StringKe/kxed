import { Editor, Extension } from '@tiptap/core'
import type { Node } from '@tiptap/pm/model'
import { EditorState, Plugin, Selection } from '@tiptap/pm/state'
import { Decoration, DecorationSet, type EditorProps } from '@tiptap/pm/view'
import { StarterKit } from '@tiptap/starter-kit'
import { FIELD_PREFIX } from '../../dom/field-path'
import { nodeDepth } from './doc'
import { imageNode } from './image'
import { linkMark } from './link'
import { STYLES, textLayout, textStyle } from './style'
import { tableExtensions } from './table'

// 服务端渲染字段时写下的配置；imageUrl 与 accept 只在图片工具生效时出现。
export interface RichTextConfig {
  name: string
  target: string
  tools: readonly string[]
  protocols: readonly string[]
  maxDepth: number
  maxWireBytes: number
  class: string
  imageUrl?: string
  accept?: string
  maxBytes?: number
  text: Record<'uploadFailed' | 'tooLarge' | 'unsupported' | 'uploading' | 'tooLong' | 'unsupportedContent', string>
}

// 方向只写在最外层块上：auto 计算时跳过自带 dir 的后代，里层再写，列表与引用就得不到方向。用装饰而不是节点属性，取值、复制与粘贴都不带它。
const blockDirection = Extension.create({
  name: 'blockDirection',
  addProseMirrorPlugins: () => [
    new Plugin({
      props: {
        decorations({ doc }) {
          const blocks: Decoration[] = []
          doc.forEach((node, offset) => {
            if (node.type.name !== 'codeBlock' && node.type.name !== 'image') blocks.push(Decoration.node(offset, offset + node.nodeSize, { dir: 'auto' }))
          })
          return DecorationSet.create(doc, blocks)
        },
      },
    }),
  ],
})

export function headingLevels(tools: readonly string[]): (2 | 3)[] {
  return ([2, 3] as const).filter((level) => tools.includes(`heading${level}`))
}

// 组件外按字段路径找编辑区与取值时用它；config.name 按位置命名，在 Repeater 里与按条目身份的路径不同。
export function fieldPath(config: RichTextConfig): string {
  return config.target.slice(FIELD_PREFIX.length)
}

export function createEditor(element: HTMLElement, config: RichTextConfig, editorProps: EditorProps, offersTarget: (target: string) => boolean): Editor {
  const has = (tool: string) => config.tools.includes(tool)
  const lists = has('bullet') || has('number')
  const levels = headingLevels(config.tools)
  const kit = StarterKit.configure({
    // 表格只放进最外层，要换成自己的 doc 节点。
    ...(has('table') && { document: false }),
    link: false,
    underline: has('underline') && {},
    code: false,
    horizontalRule: false,
    // 它在以图片或代码块结尾的文档末尾自动补空段落，补出来的段落会进字段值。
    trailingNode: false,
    bold: has('bold') && {},
    italic: has('italic') && {},
    strike: has('strike') && {},
    heading: levels.length > 0 && { levels },
    blockquote: has('quote') && {},
    codeBlock: has('code') && { HTMLAttributes: { dir: 'ltr' } },
    bulletList: has('bullet') && {},
    orderedList: has('number') && {},
    listItem: lists && {},
    listKeymap: lists && {},
  })
  return new Editor({
    element,
    injectCSS: false,
    extensions: [
      kit,
      blockDirection,
      // 粘贴、Tab 缩进与表格插入都走事务，超过服务端层数上限的整笔拒绝。
      Extension.create({
        name: 'depthLimit',
        addProseMirrorPlugins: () => [new Plugin({ filterTransaction: (tr) => !tr.docChanged || nodeDepth(tr.doc) <= config.maxDepth })],
      }),
      textLayout(config.tools),
      ...(config.tools.some((tool) => tool in STYLES) ? [textStyle(config.tools)] : []),
      ...(has('link') ? [linkMark(config.protocols, offersTarget)] : []),
      ...(has('image') && config.imageUrl ? [imageNode(config.imageUrl)] : []),
      ...(has('table') ? tableExtensions : []),
    ],
    editorProps,
  })
}

// 换上另一份文档，doc 为 null 时换成空文档。载入不算用户改动，不触发 update。
export function loadDocument(editor: Editor, doc: Node | null) {
  const { state, view } = editor
  const content = (doc ?? state.schema.topNodeType.createAndFill()!).content
  view.dispatch(state.tr.replaceWith(0, state.doc.content.size, content).setMeta('preventUpdate', true))
  const { doc: loaded, selection, plugins } = editor.state
  // 默认会选中结尾的图片，聚焦后接着打字就把它替换掉；光标改放在最后一处文字里。
  const caret = Selection.findFrom(loaded.resolve(loaded.content.size), -1, true) ?? selection
  // 换一份新状态来清空撤销记录：旧步骤会按位置映射到新文档上，撤销全选删除会把换掉的内容接到新文档后面。
  view.updateState(EditorState.create({ doc: loaded, selection: caret, plugins }))
}

// 可编辑元素由脚本建出来，服务端写不到它：字段名、错误标记与 aria 经这里转交。
export function editableAttributes(config: RichTextConfig, aria: Record<string, string>, locked: string): Record<string, string> {
  return {
    class: `${config.class} kxed-rich-text-body`,
    role: 'textbox',
    'aria-multiline': 'true',
    'data-livecell-invalid-for': fieldPath(config),
    ...aria,
    ...(locked === 'disabled' && { 'aria-disabled': 'true' }),
    // 只读时编辑器不给停靠点，补上才能用键盘进去读。
    ...(locked === 'readonly' && { 'aria-readonly': 'true', tabindex: '0' }),
  }
}
