import * as React from 'react'
import { createFileRoute } from '@tanstack/react-router'
import {
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  Divider,
  Form,
  FormField,
  Spinner,
  TextField,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  CheckIcon,
  RefreshCwIcon,
  SaveIcon,
} from 'lucide-react'
import { ResponseError, type ProjectConfigResponse } from 'studio-api-client'
import {
  Inline,
  PageBody,
  PageTitle,
  Stack,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/settings/configuration')({
  component: ConfigurationSettingsPage,
})

function ConfigurationSettingsPage() {
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()

  const [config, setConfig] = React.useState<ProjectConfigResponse | null>(null)
  const [draft, setDraft] = React.useState('')
  const [loading, setLoading] = React.useState(true)
  const [saving, setSaving] = React.useState(false)
  const [savedNotice, setSavedNotice] = React.useState(false)
  const [conflict, setConflict] = React.useState(false)
  const [error, setError] = React.useState<string | null>(null)

  const loadConfig = React.useCallback(async () => {
    if (!client) return
    setLoading(true)
    setError(null)
    setConflict(false)
    try {
      const resp = await client.settings.getProjectConfig({
        projectId: project.id,
      })
      setConfig(resp)
      setDraft(resp.content)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to load configuration',
      )
    } finally {
      setLoading(false)
    }
  }, [client, project.id])

  React.useEffect(() => {
    void loadConfig()
  }, [loadConfig])

  const isDirty = config !== null && draft !== config.content

  const handleSave = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!client || !config) return
    setSaving(true)
    setError(null)
    setConflict(false)
    setSavedNotice(false)
    try {
      const updated = await client.settings.putProjectConfig({
        projectId: project.id,
        updateProjectConfigRequest: {
          content: draft,
          expectedRevision: config.revision ?? undefined,
        },
      })
      setConfig(updated)
      setDraft(updated.content)
      setSavedNotice(true)
      window.setTimeout(() => setSavedNotice(false), 2000)
    } catch (err) {
      if (err instanceof ResponseError && err.response.status === 409) {
        setConflict(true)
      } else if (err instanceof ResponseError) {
        const text = await err.response.text().catch(() => err.message)
        setError(text || err.message)
      } else {
        setError(
          err instanceof Error ? err.message : 'Failed to save configuration',
        )
      }
    } finally {
      setSaving(false)
    }
  }

  return (
    <>
      <PageHeader
        crumbs={[
          { label: t('Projects'), to: '/' },
          {
            label: project.name,
            to: '/p/$projectId',
            params: { projectId: project.id },
          },
          { label: t('Settings') },
          { label: t('Configuration') },
        ]}
        actions={
          <Button
            size="small"
            variant="normal"
            disabled={loading}
            onClick={() => void loadConfig()}
          >
            {loading ? <Spinner size="small" /> : <RefreshCwIcon size={14} />}
            {t('Reload')}
          </Button>
        }
      />

      <PageBody>
        {loading && !config ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : config ? (
          <Stack gap="var(--spacing-4)">
            {conflict ? (
              <Callout
                tint="warning"
                icon={<AlertCircleIcon size={16} />}
                title={t('File changed on disk')}
                action={
                  <Button
                    size="small"
                    variant="outlined"
                    onClick={() => void loadConfig()}
                  >
                    {t('Reload')}
                  </Button>
                }
              >
                {t(
                  'The file was modified externally (409 Conflict). Reload to get the latest content before saving.',
                )}
              </Callout>
            ) : null}

            {config.parseError ? (
              <Callout
                tint="danger"
                icon={<AlertCircleIcon size={16} />}
                title={t('Parse error')}
              >
                {config.parseError}
              </Callout>
            ) : null}

            {error ? (
              <Callout
                tint="danger"
                icon={<AlertCircleIcon size={16} />}
                title={t('Error')}
              >
                {error}
              </Callout>
            ) : null}

            <Card variant="raised" size="large">
              <Form onSubmit={(e) => void handleSave(e)}>
                <Stack gap="var(--spacing-4)">
                  <Inline justify="space-between">
                    <Inline gap="var(--spacing-2)">
                      <Code>{config.path}</Code>
                      {config.revision ? (
                        <span
                          style={{
                            fontSize: '12px',
                            color: 'var(--color-content-subtle)',
                          }}
                        >
                          {t('Revision')}:{' '}
                          <Code>{config.revision.slice(0, 12)}</Code>
                        </span>
                      ) : null}
                    </Inline>
                    <Inline gap="var(--spacing-2)">
                      <Badge
                        size="small"
                        variant="tinted"
                        tint={
                          isDirty
                            ? 'warning'
                            : config._exists
                              ? 'success'
                              : 'neutral'
                        }
                      >
                        {isDirty
                          ? t('Unsaved changes')
                          : config._exists
                            ? t('On disk')
                            : t('New file')}
                      </Badge>
                      <Badge
                        size="small"
                        variant="tinted"
                        tint={config.valid ? 'success' : 'danger'}
                      >
                        {config.valid ? t('Valid') : t('Invalid')}
                      </Badge>
                    </Inline>
                  </Inline>

                  <Divider />

                  <FormField label={t('YAML source')}>
                    <TextField
                      multiline
                      mono
                      rows={20}
                      value={draft}
                      onChange={(e) => setDraft(e.target.value)}
                      placeholder="name: my-app"
                    />
                  </FormField>

                  <ActionBar align="end">
                    {savedNotice ? (
                      <Badge size="small" variant="tinted" tint="success">
                        <CheckIcon size={12} /> {t('Saved')}
                      </Badge>
                    ) : null}
                    <Button
                      size="small"
                      variant="normal"
                      disabled={!isDirty || saving}
                      onClick={() => void loadConfig()}
                    >
                      {t('Reload')}
                    </Button>
                    <Button
                      type="submit"
                      size="small"
                      variant="filled"
                      disabled={saving || (!isDirty && config._exists)}
                    >
                      {saving ? (
                        <Spinner size="small" />
                      ) : (
                        <SaveIcon size={14} />
                      )}
                      {saving ? t('Saving…') : t('Save')}
                    </Button>
                  </ActionBar>
                </Stack>
              </Form>
            </Card>
          </Stack>
        ) : error ? (
          <Callout
            tint="danger"
            icon={<AlertCircleIcon size={16} />}
            title={t('Error')}
          >
            {error}
          </Callout>
        ) : null}
      </PageBody>
    </>
  )
}
