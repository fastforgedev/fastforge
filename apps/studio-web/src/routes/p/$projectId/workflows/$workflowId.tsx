import * as React from 'react'
import { createFileRoute, useNavigate } from '@tanstack/react-router'
import {
  Accordion,
  AccordionItem,
  ActionBar,
  Badge,
  Button,
  Callout,
  Card,
  Code,
  CodeBlock,
  Divider,
  Form,
  FormField,
  PillTabs,
  Select,
  Spinner,
  Switch,
  Tag,
  TextField,
} from '@dazzlabs/dazzui'
import { AlertCircleIcon, PlayIcon } from 'lucide-react'
import type { WorkflowDetail } from 'studio-api-client'
import {
  FormGrid,
  Inline,
  PageBody,
  PageTitle,
  SectionHeader,
  Stack,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'

export const Route = createFileRoute('/p/$projectId/workflows/$workflowId')({
  component: WorkflowDetailPage,
})

function WorkflowDetailPage() {
  const { workflowId } = Route.useParams()
  const project = useCurrentProject()
  const { client } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [workflow, setWorkflow] = React.useState<WorkflowDetail | null>(null)
  const [loading, setLoading] = React.useState(true)
  const [error, setError] = React.useState<string | null>(null)
  const [tab, setTab] = React.useState<'structure' | 'yaml'>('structure')
  const [inputs, setInputs] = React.useState<Record<string, string>>({})
  const [starting, setStarting] = React.useState(false)
  const [runError, setRunError] = React.useState<string | null>(null)

  React.useEffect(() => {
    if (!client) return
    let active = true
    setLoading(true)
    setError(null)

    void client.workflows
      .getWorkflow({ projectId: project.id, workflowId })
      .then((detail) => {
        if (!active) return
        setWorkflow(detail)
        const defaults: Record<string, string> = {}
        for (const input of detail.inputs) {
          defaults[input.name] =
            input.defaultValue ??
            (input.inputType === 'boolean'
              ? 'false'
              : input.options[0] ?? '')
        }
        setInputs(defaults)
        setLoading(false)
      })
      .catch((err) => {
        if (!active) return
        setError(
          err instanceof Error ? err.message : 'Failed to load workflow',
        )
        setLoading(false)
      })

    return () => {
      active = false
    }
  }, [client, project.id, workflowId])

  const handleRun = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!client || !workflow) return
    setStarting(true)
    setRunError(null)
    try {
      const created = await client.runs.createProjectRun({
        projectId: project.id,
        createRunRequest: {
          kind: 'workflow',
          workflowId: workflow.id,
          event: 'workflow_dispatch',
          inputs,
        },
      })
      void navigate({
        to: '/p/$projectId/runs/$runId',
        params: { projectId: project.id, runId: created.id },
      })
    } catch (err) {
      setRunError(
        err instanceof Error ? err.message : 'Failed to start workflow run',
      )
      setStarting(false)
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
          {
            label: t('Workflows'),
            to: '/p/$projectId/workflows',
            params: { projectId: project.id },
          },
          { label: workflow?.name ?? workflowId },
        ]}
      />

      <PageBody>
        {loading && !workflow ? (
          <Card variant="outlined" size="large">
            <Spinner size="medium" />
          </Card>
        ) : error || !workflow ? (
          <Callout
            tint="danger"
            icon={<AlertCircleIcon size={16} />}
            title={t('Error')}
          >
            {error ?? 'Workflow not found'}
          </Callout>
        ) : (
          <>
            <PageTitle
              title={workflow.name}
              description={
                <Inline gap="var(--spacing-2)">
                  <Code>{workflow.path}</Code>
                  <Tag size="small">{workflow.source}</Tag>
                  {workflow.triggers.map((trigger) => (
                    <Tag key={trigger} size="small">
                      {trigger}
                    </Tag>
                  ))}
                </Inline>
              }
            />

            {workflow.parseError ? (
              <Callout
                tint="danger"
                icon={<AlertCircleIcon size={16} />}
                title={t('Parse error')}
              >
                {workflow.parseError}
              </Callout>
            ) : null}

            <Card variant="raised" size="large">
              <Form onSubmit={(e) => void handleRun(e)}>
                <Stack gap="var(--spacing-4)">
                  <SectionHeader
                    title={t('Run workflow')}
                    actions={
                      <Button
                        type="submit"
                        variant="filled"
                        size="small"
                        disabled={starting || Boolean(workflow.parseError)}
                      >
                        {starting ? (
                          <Spinner size="small" />
                        ) : (
                          <PlayIcon size={14} />
                        )}
                        {starting ? t('Starting run…') : t('Run workflow')}
                      </Button>
                    }
                  />

                  {runError ? (
                    <Callout
                      tint="danger"
                      icon={<AlertCircleIcon size={16} />}
                    >
                      {runError}
                    </Callout>
                  ) : null}

                  {workflow.inputs.length === 0 ? (
                    <Callout tint="neutral">
                      {t('No dispatch inputs defined for this workflow.')}
                    </Callout>
                  ) : (
                    <FormGrid>
                      {workflow.inputs.map((input) => {
                        const val = inputs[input.name] ?? ''
                        const label = input.required
                          ? `${input.name} (${t('Required')})`
                          : input.name

                        if (input.inputType === 'boolean') {
                          return (
                            <FormField
                              key={input.name}
                              label={label}
                              hint={input.description ?? undefined}
                            >
                              <Switch
                                checked={val === 'true'}
                                onCheckedChange={(checked) =>
                                  setInputs((prev) => ({
                                    ...prev,
                                    [input.name]: checked ? 'true' : 'false',
                                  }))
                                }
                              />
                            </FormField>
                          )
                        }

                        if (
                          input.inputType === 'choice' &&
                          input.options.length > 0
                        ) {
                          return (
                            <FormField
                              key={input.name}
                              label={label}
                              hint={input.description ?? undefined}
                            >
                              <Select
                                value={val}
                                onValueChange={(next) =>
                                  setInputs((prev) => ({
                                    ...prev,
                                    [input.name]: next,
                                  }))
                                }
                                options={input.options.map((opt) => ({
                                  value: opt,
                                  label: opt,
                                }))}
                              />
                            </FormField>
                          )
                        }

                        return (
                          <FormField
                            key={input.name}
                            label={label}
                            hint={input.description ?? undefined}
                          >
                            <TextField
                              value={val}
                              required={input.required}
                              onValueChange={(next) =>
                                setInputs((prev) => ({
                                  ...prev,
                                  [input.name]: next,
                                }))
                              }
                              placeholder={input.defaultValue ?? ''}
                            />
                          </FormField>
                        )
                      })}
                    </FormGrid>
                  )}
                </Stack>
              </Form>
            </Card>

            <Stack gap="var(--spacing-3)">
              <SectionHeader
                title={t('Jobs')}
                actions={
                  <PillTabs<'structure' | 'yaml'>
                    value={tab}
                    onValueChange={setTab}
                    items={[
                      {
                        value: 'structure',
                        label: t('Structure'),
                        count: workflow.jobs.length,
                      },
                      { value: 'yaml', label: t('YAML source') },
                    ]}
                  />
                }
              />

              {tab === 'structure' ? (
                <Card variant="outlined" size="small">
                  <Accordion
                    divided
                    multiple
                    defaultValue={workflow.jobs.map((j) => j.id)}
                  >
                    {workflow.jobs.map((job) => (
                      <AccordionItem
                        key={job.id}
                        value={job.id}
                        title={job.name || job.id}
                        meta={
                          <ActionBar>
                            <Tag size="small">{job.runsOn}</Tag>
                            <Badge size="small" variant="tinted" tint="neutral">
                              {t('Steps')}: {job.steps.length}
                            </Badge>
                          </ActionBar>
                        }
                      >
                        <Stack gap="var(--spacing-2)">
                          {job.needs.length > 0 ? (
                            <Inline gap="var(--spacing-2)">
                              <span
                                style={{
                                  fontSize: '12px',
                                  color: 'var(--color-content-subtle)',
                                }}
                              >
                                {t('Needs')}:
                              </span>
                              {job.needs.map((dep) => (
                                <Tag key={dep} size="small">
                                  {dep}
                                </Tag>
                              ))}
                            </Inline>
                          ) : null}
                          {job.steps.map((step, index) => (
                            <React.Fragment
                              key={step.id ?? `${job.id}-step-${index}`}
                            >
                              {index > 0 ? <Divider /> : null}
                              <Stack gap="var(--spacing-1)">
                                <strong style={{ fontSize: '13px' }}>
                                  {step.name ??
                                    step.uses ??
                                    `${t('Steps')} #${index + 1}`}
                                </strong>
                                {step.uses ? (
                                  <Code>{step.uses}</Code>
                                ) : step.run ? (
                                  <Code>{step.run}</Code>
                                ) : null}
                              </Stack>
                            </React.Fragment>
                          ))}
                        </Stack>
                      </AccordionItem>
                    ))}
                  </Accordion>
                </Card>
              ) : (
                <CodeBlock
                  title={workflow.path}
                  language="yaml"
                  lineNumbers
                  copyable
                  code={workflow.rawYaml}
                />
              )}
            </Stack>
          </>
        )}
      </PageBody>
    </>
  )
}
