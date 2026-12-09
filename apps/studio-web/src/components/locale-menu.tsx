import { IconButton, Menu } from '@dazzlabs/dazzui'
import { LanguagesIcon } from 'lucide-react'
import { useI18n } from '#/lib/i18n'

export function LocaleMenu() {
  const { locale, setLocale, t } = useI18n()
  const languages = [
    { value: 'en', label: 'English' },
    { value: 'zh-CN', label: '简体中文' },
  ] as const

  return (
    <Menu
      align="end"
      trigger={
        <IconButton label={t('Language')} size="small">
          <LanguagesIcon aria-hidden />
        </IconButton>
      }
      items={languages.map((language) => ({
        label: t(language.label),
        checked: locale === language.value,
        onSelect: () => setLocale(language.value),
      }))}
    />
  )
}
