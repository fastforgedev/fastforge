import {
  Form,
  FormField,
  IconButton,
  Popover,
  SegmentedControl,
  Select,
} from '@dazzlabs/dazzui'
import { MoonIcon, SunIcon } from 'lucide-react'

import { useI18n } from '#/lib/i18n'
import { themeLabel, themeNames, useTheme } from '#/lib/theme'
import type { Mode } from '#/lib/theme'

export function ThemeToggle() {
  const { t } = useI18n()
  const { mode, theme, setMode, setTheme } = useTheme()

  const dazzThemes = themeNames.filter((name) => !name.startsWith('omarchy-'))
  const omarchyThemes = themeNames.filter((name) => name.startsWith('omarchy-'))

  return (
    <Popover
      align="end"
      title={t('Appearance')}
      width="16rem"
      trigger={
        <IconButton label={t('Toggle theme')} size="small">
          {mode === 'dark' ? <MoonIcon aria-hidden /> : <SunIcon aria-hidden />}
        </IconButton>
      }
    >
      <Form>
        <SegmentedControl<Mode>
          aria-label={t('Appearance')}
          stretch
          value={mode}
          onValueChange={setMode}
          items={[
            { value: 'light', label: t('Light') },
            { value: 'dark', label: t('Dark') },
          ]}
        />
        <FormField label={t('Theme')}>
          <Select
            value={theme}
            onValueChange={setTheme}
            options={[
              {
                label: 'DazzUI',
                options: dazzThemes.map((name) => ({
                  value: name,
                  label: name === 'studio' ? t('Default') : themeLabel(name),
                })),
              },
              ...(omarchyThemes.length > 0
                ? [
                    {
                      label: 'Omarchy',
                      options: omarchyThemes.map((name) => ({
                        value: name,
                        label: themeLabel(name.slice(8)),
                      })),
                    },
                  ]
                : []),
            ]}
          />
        </FormField>
      </Form>
    </Popover>
  )
}
