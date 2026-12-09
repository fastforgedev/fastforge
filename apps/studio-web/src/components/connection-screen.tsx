import * as React from 'react'
import {
  ActionBar,
  Button,
  Callout,
  Card,
  CodeBlock,
  Divider,
  Form,
  FormField,
  Spinner,
  TextField,
} from '@dazzlabs/dazzui'
import { AlertCircleIcon, TerminalIcon } from 'lucide-react'
import { BrandIcon } from '#/components/brand-icon'
import { LocaleMenu } from '#/components/locale-menu'
import { PageBody, PageTitle, Stack } from '#/components/page-body'
import { ThemeToggle } from '#/components/theme-toggle'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'

export function ConnectionScreen() {
  const { status, credentials, errorMessage, connect, retry } = useConnection()
  const { t } = useI18n()

  const [serverUrl, setServerUrl] = React.useState(
    credentials?.serverUrl ?? 'http://127.0.0.1:7391',
  )
  const [token, setToken] = React.useState(credentials?.token ?? '')
  const [validationError, setValidationError] = React.useState<string | null>(
    null,
  )

  const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!serverUrl.trim() || !token.trim()) {
      setValidationError(t('Server URL and token are required.'))
      return
    }
    setValidationError(null)
    await connect({ serverUrl, token })
  }

  return (
    <div style={{ minHeight: '100svh', display: 'flex', flexDirection: 'column' }}>
      <header>
        <ActionBar
          align="between"
          style={{
            minHeight: 'var(--frame-titlebar-size)',
            paddingInline: 'var(--spacing-5)',
          }}
        >
          <ActionBar>
            <BrandIcon size={20} />
            <strong>{t('Fastforge Studio')}</strong>
          </ActionBar>
          <ActionBar>
            <ThemeToggle />
            <LocaleMenu />
          </ActionBar>
        </ActionBar>
        <Divider />
      </header>

      <PageBody maxWidth="560px">
        <PageTitle
          title={t('Connect to local Fastforge Studio')}
          description={t(
            'Run `fastforge studio` in your terminal to start a local server, or enter its URL and token below.',
          )}
        />

        <CodeBlock
          title={t('Quick start')}
          language="sh"
          copyable
          code="fastforge studio"
        />

        <Card variant="outlined" size="large">
          <Form onSubmit={(e) => void handleSubmit(e)}>
            <Stack gap="var(--spacing-4)">
              {status === 'error' ? (
                <Callout
                  tint="danger"
                  icon={<AlertCircleIcon size={16} />}
                  title={t('Connection error')}
                  action={
                    credentials ? (
                      <Button
                        size="small"
                        variant="outlined"
                        onClick={() => void retry()}
                      >
                        {t('Retry')}
                      </Button>
                    ) : undefined
                  }
                >
                  {errorMessage ??
                    t(
                      'Could not reach the local Studio server. Make sure `fastforge studio` is running and the token is valid.',
                    )}
                </Callout>
              ) : null}

              {validationError ? (
                <Callout tint="warning" icon={<AlertCircleIcon size={16} />}>
                  {validationError}
                </Callout>
              ) : null}

              <FormField label={t('Server URL')}>
                <TextField
                  mono
                  value={serverUrl}
                  onValueChange={setServerUrl}
                  placeholder="http://127.0.0.1:7391"
                />
              </FormField>

              <FormField
                label={t('Access token')}
                hint={t('Paste the token printed by `fastforge studio`')}
              >
                <TextField
                  mono
                  type="password"
                  value={token}
                  onValueChange={setToken}
                  placeholder="ff_studio_..."
                />
              </FormField>

              <ActionBar align="end">
                <Button
                  type="submit"
                  variant="filled"
                  size="medium"
                  disabled={status === 'connecting'}
                >
                  {status === 'connecting' ? (
                    <>
                      <Spinner size="small" />
                      {t('Connecting…')}
                    </>
                  ) : (
                    <>
                      <TerminalIcon size={14} />
                      {t('Connect')}
                    </>
                  )}
                </Button>
              </ActionBar>
            </Stack>
          </Form>
        </Card>
      </PageBody>
    </div>
  )
}
