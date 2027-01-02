import { describe, expect, it } from 'vitest'
import {
  DEVICE_FRAME_PRESETS,
  countChars,
  defaultPresetForStore,
  evaluateFieldRule,
  moveArrayItem,
  validateLocalesClient,
  type CatalogFieldRule,
} from './catalog-api'

const APP_STORE_RULES: CatalogFieldRule[] = [
  {
    key: 'name',
    label: 'App Name',
    maxChars: 30,
    required: true,
    multiline: false,
    scope: 'info',
  },
  {
    key: 'subtitle',
    label: 'Subtitle',
    maxChars: 30,
    required: false,
    multiline: false,
    scope: 'info',
  },
  {
    key: 'description',
    label: 'Description',
    maxChars: 4000,
    required: true,
    multiline: true,
    scope: 'version',
  },
]

describe('catalog-api validation & helpers', () => {
  it('counts Unicode code points accurately for CJK and emoji', () => {
    expect(countChars('快锻')).toBe(2)
    expect(countChars('🚀Fast')).toBe(5)
  })

  it('evaluates ok, near-limit, over-limit, and missing-required states', () => {
    const nameRule = APP_STORE_RULES[0]
    expect(evaluateFieldRule(nameRule, '').state).toBe('missing')
    expect(evaluateFieldRule(nameRule, 'Fastforge').state).toBe('ok')
    expect(evaluateFieldRule(nameRule, 'a'.repeat(26)).state).toBe('near')
    expect(evaluateFieldRule(nameRule, 'a'.repeat(31)).state).toBe('over')
  })

  it('aggregates errors and warnings across multiple locales', () => {
    const summary = validateLocalesClient(APP_STORE_RULES, {
      'en-US': {
        name: 'Fastforge',
        subtitle: 'This subtitle exceeds thirty characters easily',
        description: 'Ship faster everywhere.',
      },
      'zh-Hans': {
        name: '快锻',
        subtitle: '',
        description: '',
      },
    })

    expect(summary.valid).toBe(false)
    expect(summary.errorCount).toBe(1)
    expect(summary.warningCount).toBe(1)
    expect(summary.issues.some((i) => i.locale === 'en-US' && i.field === 'subtitle')).toBe(true)
    expect(summary.issues.some((i) => i.locale === 'zh-Hans' && i.field === 'description')).toBe(
      true,
    )
  })

  it('reorders arrays immutably via moveArrayItem', () => {
    const original = ['001_a.png', '002_b.png', '003_c.png']
    const moved = moveArrayItem(original, 2, 0)
    expect(moved).toEqual(['003_c.png', '001_a.png', '002_b.png'])
    expect(original).toEqual(['001_a.png', '002_b.png', '003_c.png'])
  })

  it('provides compliant store device presets', () => {
    expect(defaultPresetForStore('appstore').width).toBe(1320)
    expect(defaultPresetForStore('appstore').height).toBe(2868)
    expect(defaultPresetForStore('googleplay').deviceType).toBe('phone_screenshots')
    expect(defaultPresetForStore('msstore').deviceType).toBe('desktop_screenshots')
    expect(DEVICE_FRAME_PRESETS.length).toBeGreaterThanOrEqual(6)
  })
})
