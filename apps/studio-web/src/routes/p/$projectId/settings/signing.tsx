import * as React from 'react'
import { createFileRoute } from '@tanstack/react-router'
import {
  Accordion,
  AccordionItem,
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  Divider,
  EmptyState,
  Spinner,
  Tag,
} from '@dazzlabs/dazzui'
import { AlertCircleIcon, RefreshCwIcon, ShieldCheckIcon } from 'lucide-react'
import type { ProjectSigningResponse } from 'studio-api-client'
import {
  PageBody,
  PageTitle,
  Stack,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { useConnection } from '#/lib/connection'
import { signingStatusLabel, signingStatusTint } from '#/lib/format'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/settings/signing')({
  component: SigningSettingsPage,
})

function SigningSettingsPage() {
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()

  const [signing, setSigning] = React.useState<ProjectSigningResponse | null>(
    null,
  )
  const [loading, setLoading] = React.useState(true)
  const [error, setError] = React.useState<string | null>(null)

  const loadSigning = React.useCallback(async () => {
    if (!client) return
    setLoading(true)
    setError(null)
    try {
      const resp = await client.settings.getProjectSigning({
        projectId: project.id,
      })
      setSigning(resp)
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : 'Failed to load signing readiness',
      )
    } finally {
      setLoading(false)
    }
  }, [client, project.id])

  React.useEffect(() => {
    void loadSigning()
  }, [loadSigning])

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
          { label: t('Signing') },
        ]}
        actions={
          <Button
            size="small"
            variant="normal"
            disabled={loading}
            onClick={() => void loadSigning()}
          >
            {loading ? <Spinner size="small" /> : <RefreshCwIcon size={14} />}
            {t('Refresh')}
          </Button>
        }
      />

      <PageBody>
        {error ? (
          <Callout
            tint="danger"
            icon={<AlertCircleIcon size={16} />}
            title={t('Error')}
          >
            {error}
          </Callout>
        ) : null}

        {loading && !signing ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : !signing || signing.groups.length === 0 ? (
          <Card variant="outlined" size="large">
            <EmptyState title={t('No signing checks reported.')} />
          </Card>
        ) : (
          <Card variant="outlined" size="small">
            <Accordion
              divided
              multiple
              defaultValue={signing.groups.map((g) => g.platform)}
            >
              {signing.groups.map((group) => (
                <AccordionItem
                  key={group.platform}
                  value={group.platform}
                  title={group.label}
                  meta={
                    <ActionBar>
                      <Tag size="small">{group.platform}</Tag>
                      <Badge size="small" variant="tinted" tint="neutral">
                        {group.items.length}
                      </Badge>
                    </ActionBar>
                  }
                >
                  <Stack gap="var(--spacing-3)">
                    {group.items.map((item, idx) => (
                      <React.Fragment key={item.id}>
                        {idx > 0 ? <Divider /> : null}
                        <div
                          style={{
                            display: 'flex',
                            alignItems: 'flex-start',
                            justifyContent: 'space-between',
                            gap: 'var(--spacing-4)',
                          }}
                        >
                          <div
                            style={{
                              display: 'flex',
                              alignItems: 'flex-start',
                              gap: 'var(--spacing-2-5, 10px)',
                              minWidth: 0,
                              flex: 1,
                            }}
                          >
                            <ShieldCheckIcon
                              size={15}
                              style={{
                                flexShrink: 0,
                                marginTop: '2px',
                                color: 'var(--color-content-subtle)',
                              }}
                            />
                            <Stack gap="var(--spacing-1)">
                              <strong style={{ fontSize: '13px' }}>
                                {item.name}
                              </strong>
                              {item.source ? (
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                  }}
                                >
                                  {t('Source')}: <Code>{item.source}</Code>
                                </span>
                              ) : null}
                              {item.hint ? (
                                <span
                                  style={{
                                    fontSize: '12px',
                                    color: 'var(--color-content-subtle)',
                                    overflowWrap: 'anywhere',
                                  }}
                                >
                                  {t('Hint')}: {item.hint}
                                </span>
                              ) : null}
                            </Stack>
                          </div>
                          <Badge
                            size="small"
                            variant="tinted"
                            tint={signingStatusTint(item.status)}
                            style={{ flexShrink: 0 }}
                          >
                            {signingStatusLabel(item.status, t)}
                          </Badge>
                        </div>
                      </React.Fragment>
                    ))}
                  </Stack>
                </AccordionItem>
              ))}
            </Accordion>
          </Card>
        )}
      </PageBody>
    </>
  )
}
