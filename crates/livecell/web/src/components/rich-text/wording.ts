import type { Jodit } from './loader'

// Jodit 自带的中文词典里缺的、值仍是英文的和译错的条目，键是它代码里的英文原文。应用可以用 `options` 的 `i18n` 再覆盖。
const ZH_CN: Record<string, string> = {
  Src: '图片地址',
  Title: '标题',
  Alternative: '替代文字',
  'Alternative text': '替代文字',
  Link: '链接',
  Classes: '样式类名',
  Margins: '外边距',
  'Border radius': '圆角',
  top: '上',
  right: '右',
  bottom: '下',
  left: '左',
  URL: '网址',
  'Aria label': '无障碍名称',
  'Class name': '样式类名',
  'Insert className': '设置样式类名',
  'No follow': '不让搜索引擎跟踪（nofollow）',
  'Line height': '行高',
  strikethrough: '删除线',
  'Lower Alpha': '小写字母',
  'Lower Greek': '小写希腊字母',
  'Lower Roman': '小写罗马数字',
  'Upper Alpha': '大写字母',
  'Upper Roman': '大写罗马数字',
  'Theme fonts': '主题字体',
  'Used fonts': '已用字体',
  'System fonts': '系统字体',
  'Google Fonts': 'Google 字体',
  Empty: '没有内容',
  Break: '换行',
  Clear: '清除',
  Spellcheck: '拼写检查',
  'Search error': '查找出错',
  'Paste Storage': '粘贴历史',
  'Paste from clipboard': '从剪贴板粘贴',
  'Speech Recognize': '语音输入',
  'Speech recognize API unsupported in your browser': '浏览器不支持语音输入',
  Sound: '提示音',
  'Interim Results': '显示临时结果',
  'Voice unavailable': '无法使用麦克风',
  'Not allowed': '没有权限',
  'Language unavailable': '不支持这种语言',
  file: '文件',
  'type name': '输入名称',
  'type dir name': '输入文件夹名称',
  'Upload file': '上传文件',
  'Remove file': '删除文件',
  'Update file list': '刷新文件列表',
  'Select file': '选择文件',
  'Edit image': '编辑图片',
  'Tiles view': '平铺显示',
  'List view': '列表显示',
  'File "%s" was deleted': '文件「%s」已删除',
  'Save in new file': '另存为新文件',
  'The name should not be empty': '名称不能为空',
  'There was an error loading %s': '%s 加载失败',
  'You can only edit your own images. Download this image on the host?': '只能编辑本站的图片。要把这张图片下载到本站吗？',
  'Need files': '没有选择文件',
  'Upload canceled': '上传已取消',
  'Connection error': '连接失败',
  'AI Commands': 'AI 指令',
  'AI Assistant': 'AI 助手',
  'Improve writing': '改进文字',
  'Make shorter': '缩短',
  'Make longer': '加长',
  'Simplify language': '写得更简单',
  Summarize: '总结',
  Continue: '续写',
  'Change tone to professional': '改成专业语气',
  'Change tone to friendly': '改成友好语气',
  'Change tone to formal': '改成正式语气',
  'Change tone to casual': '改成随意语气',
  'Change tone to direct': '改成直接语气',
  'Change tone to confident': '改成自信语气',
  'Change style to business': '改成商务风格',
  'Change style to legal': '改成法律文书风格',
  'Change style of journalism': '改成新闻风格',
  'Change style to poetic': '改成诗歌风格',
  'Translate to Spanish': '译成西班牙语',
  'Translate to French': '译成法语',
  'Translate to German': '译成德语',
  'Translate to Italian': '译成意大利语',
  'Translate to Portuguese': '译成葡萄牙语',
  'Translate to English': '译成英语',
  'Translate to Chinese': '译成中文',
  'Translate to Japanese': '译成日语',
  'Translate to Korean': '译成韩语',
  'Translate to Russian': '译成俄语',
  'Translate to Arabic': '译成阿拉伯语',
  'Insert After': '插到后面',
  Submit: '提交',
  'Try Again': '重试',
  Prompt: '指令',
  'Ask AI to improve generated text': '让 AI 修改生成的文字',
}

// HTML 代码框的查找栏与读屏文字，键是 Ace 的消息编号。
const ACE_ZH_CN: Record<string, string> = {
  'search-box.find.placeholder': '查找',
  'search-box.find-all.text': '全部',
  'search-box.replace.placeholder': '替换为',
  'search-box.replace-next.text': '替换',
  'search-box.replace-all.text': '全部替换',
  'search-box.toggle-replace.title': '显示或收起替换',
  'search-box.toggle-regexp.title': '正则表达式',
  'search-box.toggle-case.title': '区分大小写',
  'search-box.toggle-whole-word.title': '全词匹配',
  'search-box.toggle-in-selection.title': '只在选中内容里查找',
  'search-box.search-counter': '第 $0 个，共 $1 个',
  'text-input.aria-label': '光标在第 $0 行',
  'text-input.aria-roledescription': '代码编辑器',
  'gutter.code-folding.closed.title': '展开代码',
  'gutter.code-folding.open.title': '收起代码',
  'editor.scroller.aria-roledescription': '代码编辑器',
  'editor.gutter.aria-roledescription': '行号栏',
  'editor.gutter.aria-label': '行号栏，按 Enter 后用方向键操作，按 Escape 退出',
}

export const dictionary = (language: string): Record<string, Record<string, string>> => (language === 'zh_cn' ? { zh_cn: ZH_CN } : {})

// 查找栏第一次打开时才按当时的消息建出来，代码框就绪时设好即可；光标位置的读屏文字已经写上，要重写一次。Ace 整份替换消息，其余条目带上原文。
export function translateAce(editor: any, language: string) {
  const { ace } = window as unknown as { ace?: any }
  const defaults = ace?.require('ace/lib/default_english_messages')?.defaultEnglishMessages
  if (language !== 'zh_cn' || !defaults) return
  ace.config.setMessages({ ...defaults, ...ACE_ZH_CN })
  if (!editor) return
  editor.textInput.setAriaLabel()
  // 键盘可达选项在代码框建好时就按英文写了这几条，这里重写。
  const { scroller, $gutter } = editor.renderer
  scroller.setAttribute('aria-roledescription', ACE_ZH_CN['editor.scroller.aria-roledescription'])
  $gutter.setAttribute('aria-roledescription', ACE_ZH_CN['editor.gutter.aria-roledescription'])
  $gutter.setAttribute('aria-label', ACE_ZH_CN['editor.gutter.aria-label'])
}

// 选表格大小的格子把读屏文字写死成英文，不经过词典，弹层打开后换掉。
export function translateTablePicker(jodit: Jodit, language: string) {
  if (language !== 'zh_cn') return
  jodit.e.on('afterOpenPopup', ({ container }: { container: HTMLElement }) => {
    const grid = container.querySelector('.jodit-form__table-creator-box [role="grid"]')
    grid?.setAttribute('aria-label', '表格大小')
    for (const cell of grid?.querySelectorAll('[role="gridcell"]') ?? []) {
      const [rows, columns] = cell.getAttribute('aria-label')!.split(' by ')
      if (columns) cell.setAttribute('aria-label', `${rows} 行 ${columns} 列`)
    }
  })
}
