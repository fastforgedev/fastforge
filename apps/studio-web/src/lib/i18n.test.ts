import { describe, expect, it } from 'vitest'
import { translate } from './i18n'

describe('i18n translate', () => {
  it('returns English key directly for en locale', () => {
    expect(translate('en', 'Local Projects')).toBe('Local Projects')
    expect(translate('en', 'Unknown Key')).toBe('Unknown Key')
  })

  it('returns Chinese translation for zh-CN locale', () => {
    expect(translate('zh-CN', 'Local Projects')).toBe('本地项目')
    expect(translate('zh-CN', 'Run workflow')).toBe('运行工作流')
  })
})
