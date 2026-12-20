// richtext bundle：富文本编辑器与它依赖的 Tiptap、ProseMirror，只有渲染了 RichText 字段的页面才加载。
import { richtext } from '../components/richtext'
import { withKxed } from './register'

withKxed((api) => {
  api.registerComponents?.((alpine, kxed) => alpine.data('kxedRichtext', () => richtext(kxed)), 'richtext')
})
