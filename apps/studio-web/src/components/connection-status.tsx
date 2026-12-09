import {
  ActionBar,
  Badge,
  Button,
  Code,
  Divider,
  Popover,
  PreferenceRow,
  PreferenceSection,
} from '@dazzlabs/dazzui'
import type { Tint } from '@dazzlabs/dazzui'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'

export function ConnectionStatusBadge() {
  const { status, credentials, meta, disconnect, retry } = useConnection()
  const { t } = useI18n()

  const tint: Tint =
    status === 'connected'
      ? 'success'
      : status === 'connecting'
        ? 'info'
        : status === 'error'
          ? 'danger'
          : 'neutral'

  const label =
    status === 'connected'
      ? t('Connected')
      : status === 'connecting'
        ? t('Connecting')
        : status === 'error'
          ? t('Connection error')
          : t('Disconnected')

  return (
    <Popover
      align="end"
      title={t('Server connection')}
      width="20rem"
      trigger={
        <Button size="small" variant="plain">
          <Badge size="small" variant="tinted" tint={tint}>
            {label}
          </Badge>
        </Button>
      }
    >
      <PreferenceSection>
        <PreferenceRow
          title={t('Server URL')}
          subtitle={
            credentials?.serverUrl ? (
              <Code>{credentials.serverUrl}</Code>
            ) : (
              t('Disconnected')
            )
          }
        />
        {meta ? (
          <PreferenceRow
            title={t('Local server')}
            subtitle={`Fastforge ${meta.fastforgeVersion} · ${meta.os}/${meta.arch}`}
          />
        ) : null}
      </PreferenceSection>
      <Divider />
      <ActionBar align="end">
        {status === 'error' ? (
          <Button size="small" variant="tinted" onClick={() => void retry()}>
            {t('Retry')}
          </Button>
        ) : null}
        {credentials ? (
          <Button
            size="small"
            variant="outlined"
            tint="danger"
            onClick={disconnect}
          >
            {t('Disconnect')}
          </Button>
        ) : null}
      </ActionBar>
    </Popover>
  )
}
