import type { KxedPlugin } from './hooks'

export const uploadPlugin: KxedPlugin = {
  name: 'kxed:upload',
  setup(kxed) {
    return kxed.directive('upload', ['change'], (element) => {
      if (!(element instanceof HTMLInputElement) || element.type !== 'file' || !element.files?.length) return
      const field = element.dataset.livecellUpload || ''
      const direct = element.dataset.livecellUploadDirect !== undefined
      void kxed.request.upload(field, element.files, { multiple: element.multiple, append: element.dataset.livecellUploadMode === 'append', direct }).catch(() => {})
    })
  },
}
