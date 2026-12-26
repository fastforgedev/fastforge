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
  EmptyState,
  Form,
  FormField,
  PillTabs,
  Select,
  Spinner,
  Switch,
  Tag,
  TextField,
} from '@dazzlabs/dazzui'
import {
  AlertCircleIcon,
  CheckCircle2Icon,
  PlayIcon,
  RefreshCwIcon,
} from 'lucide-react'
import type { WorkflowDetail, WorkflowSummary } from 'studio-api-client'
import {
  MasterDetailPane,
  MasterListRow,
  StatusDot,
} from '#/components/master-detail'
import {
  FormGrid,
  Inline,
  SectionHeader,
  Stack,
} from '#/components/page-body'
import { PageHeader } from '#/components/page-header'
import { WorkflowDagGraph } from '#/components/workflow-dag-graph'
import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'
import { useCurrentProject } from '#/lib/project-context'
import {
  validateWorkflow,
  type WorkflowValidationResponse,
} from '#/lib/workflow-dag'

export const Route = createFileRoute('/p/$projectId/workflows/')({
  component: WorkflowsWorkbenchPage,
})

function WorkflowsWorkbenchPage() {
  const project = useCurrentProject()
  const { client, credentials } = useConnection()
  const { t } = useI18n()
  const navigate = useNavigate()

  const [workflows, setWorkflows] = React.useState<WorkflowSummary[]>([])
  const [selectedId, setSelectedId] = React.useState<string | null>(null)
  const [detail, setDetail] = React.useState<WorkflowDetail | null>(null)
  const [loadingList, setLoadingList] = React.useState(true)
  const [loadingDetail, setLoadingDetail] = React.useState(false)
  const [error, setError] = React.useState<string | null>(null)
  const [tab, setTab] = React.useState<'dag' | 'structure' | 'yaml'>('dag')
  const [selectedJobId, setSelectedJobId] = React.useState<string | null>(null)
  const [validating, setValidating] = React.useState(false)
  const [validation, setValidation] =
    React.useState<WorkflowValidationResponse | null>(null)
  const [inputs, setInputs] = React.useState<Record<string, string>>({})
  const [starting, setStarting] = React.useState(false)
  const [runError, setRunError] = React.useState<string | null>(null)

  const loadWorkflows = React.useCallback(async () => {
    if (!client) return
    setLoadingList(true)
    setError(null)
    try {
      const resp = await client.workflows.listWorkflows({
        projectId: project.id,
      })
      setWorkflows(resp.items)
      setSelectedId((prev) => {
        if (prev && resp.items.some((w) => w.id === prev)) return prev
        return resp.items[0]?.id ?? null
      })
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to load workflows',
      )
    } finally {
      setLoadingList(false)
    }
  }, [client, project.id])

  React.useEffect(() => {
    void loadWorkflows()
  }, [loadWorkflows])

  React.useEffect(() => {
    if (!client || !selectedId) {
      setDetail(null)
      return
    }
    let active = true
    setLoadingDetail(true)
    setRunError(null)
    setValidation(null)
    setSelectedJobId(null)

    void client.workflows
      .getWorkflow({ projectId: project.id, workflowId: selectedId })
      .then((loaded) => {
        if (!active) return
        setDetail(loaded)
        const defaults: Record<string, string> = {}
        for (const input of loaded.inputs) {
          defaults[input.name] =
            input.defaultValue ??
            (input.inputType === 'boolean'
              ? 'false'
              : input.options[0] ?? '')
        }
        setInputs(defaults)
      })
      .catch((err) => {
        if (!active) return
        setError(
          err instanceof Error ? err.message : 'Failed to load workflow',
        )
      })
      .finally(() => {
        if (active) setLoadingDetail(false)
      })

    return () => {
      active = false
    }
  }, [client, project.id, selectedId])

  const handleValidate = async () => {
    if (!credentials || !detail) return
    setValidating(true)
    try {
      const res = await validateWorkflow(credentials, project.id, detail.id)
      setValidation(res)
    } catch (err) {
      setError(
        err instanceof Error ? err.message : 'Failed to validate workflow',
      )
    } finally {
      setValidating(false)
    }
  }

  const handleRun = async (event?: React.FormEvent<HTMLFormElement>) => {
    event?.preventDefault()
    if (!client || !detail) return
    setStarting(true)
    setRunError(null)
    try {
      const created = await client.runs.createProjectRun({
        projectId: project.id,
        createRunRequest: {
          kind: 'workflow',
          workflowId: detail.id,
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
          { label: t('Workflows') },
        ]}
        primary={
          detail ? (
            <PillTabs<'dag' | 'structure' | 'yaml'>
              value={tab}
              onValueChange={setTab}
              items={[
                {
                  value: 'dag',
                  label: t('DAG View'),
                  count: detail.jobs.length,
                },
                {
                  value: 'structure',
                  label: t('Structure'),
                  count: detail.jobs.length,
                },
                { value: 'yaml', label: t('YAML source') },
              ]}
            />
          ) : undefined
        }
        actions={
          <ActionBar>
            {detail ? (
              <>
                <Button
                  size="small"
                  variant="normal"
                  disabled={validating}
                  onClick={() => void handleValidate()}
                >
                  {validating ? (
                    <Spinner size="small" />
                  ) : (
                    <CheckCircle2Icon size={13} />
                  )}
                  {validating ? t('Validating…') : t('Validate')}
                </Button>
                <Button
                  size="small"
                  variant="filled"
                  disabled={starting || Boolean(detail.parseError)}
                  onClick={() => void handleRun()}
                >
                  {starting ? (
                    <Spinner size="small" />
                  ) : (
                    <PlayIcon size={13} />
                  )}
                  {starting ? t('Starting run…') : t('Run workflow')}
                </Button>
              </>
            ) : null}
            <Button
              size="small"
              variant="normal"
              disabled={loadingList}
              onClick={() => void loadWorkflows()}
            >
              {loadingList ? (
                <Spinner size="small" />
              ) : (
                <RefreshCwIcon size={13} />
              )}
              {t('Refresh')}
            </Button>
          </ActionBar>
        }
      />

      <MasterDetailPane
        defaultListSize={30}
        list={
          <div style={{ flex: 1, overflowY: 'auto' }}>
            {loadingList && workflows.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <Spinner size="small" />
              </div>
            ) : workflows.length === 0 ? (
              <div style={{ padding: 'var(--spacing-4)' }}>
                <EmptyState title={t('No workflows found')} />
              </div>
            ) : (
              workflows.map((wf) => (
                <MasterListRow
                  key={wf.id}
                  active={wf.id === selectedId}
                  leading={
                    <StatusDot tone={wf.parseError ? 'danger' : 'success'} />
                  }
                  title={wf.name}
                  subtitle={wf.path}
                  trailing={
                    <Badge size="small" variant="tinted" tint="neutral">
                      {wf.jobCount}
                    </Badge>
                  }
                  onClick={() => setSelectedId(wf.id)}
                />
              ))
            )}
          </div>
        }
        detail={
          <div
            style={{
              flex: 1,
              overflowY: 'auto',
              padding: 'var(--spacing-5)',
            }}
          >
            <Stack gap="var(--spacing-5)">
              {error ? (
                <Callout
                  tint="danger"
                  icon={<AlertCircleIcon size={16} />}
                  title={t('Error')}
                >
                  {error}
                </Callout>
              ) : null}

              {loadingDetail && !detail ? (
                <Spinner size="medium" />
              ) : !detail ? (
                <EmptyState title={t('No workflows found')} />
              ) : (
                <>
                  <Inline justify="space-between">
                    <Stack gap="var(--spacing-1)">
                      <strong style={{ fontSize: '16px' }}>
                        {detail.name}
                      </strong>
                      <Inline gap="var(--spacing-2)">
                        <Code>{detail.path}</Code>
                        <Tag size="small">{detail.source}</Tag>
                        {detail.triggers.map((trigger) => (
                          <Tag key={trigger} size="small">
                            {trigger}
                          </Tag>
                        ))}
                      </Inline>
                    </Stack>
                  </Inline>

                  {detail.parseError ? (
                    <Callout
                      tint="danger"
                      icon={<AlertCircleIcon size={16} />}
                      title={t('Parse error')}
                    >
                      {detail.parseError}
                    </Callout>
                  ) : null}

                  {validation ? (
                    <Callout
                      tint={
                        !validation.valid
                          ? 'danger'
                          : validation.warnings.length > 0
                            ? 'warning'
                            : 'success'
                      }
                      icon={
                        validation.valid ? (
                          <CheckCircle2Icon size={16} />
                        ) : (
                          <AlertCircleIcon size={16} />
                        )
                      }
                      title={
                        validation.valid
                          ? t('Workflow is valid')
                          : t('Workflow validation failed')
                      }
                    >
                      <Stack gap="var(--spacing-1)">
                        {validation.valid ? (
                          <span>
                            {t(
                              '{jobs} job(s), {steps} step(s), {layers} parallel stage(s).',
                              {
                                jobs: validation.jobCount,
                                steps: validation.stepCount,
                                layers: validation.layers.length,
                              },
                            )}
                          </span>
                        ) : null}
                        {validation.errors.map((msg, idx) => (
                          <span key={`err-${idx}`}>• {msg}</span>
                        ))}
                        {validation.warnings.map((msg, idx) => (
                          <span key={`warn-${idx}`}>• {msg}</span>
                        ))}
                      </Stack>
                    </Callout>
                  ) : null}

                  {runError ? (
                    <Callout
                      tint="danger"
                      icon={<AlertCircleIcon size={16} />}
                    >
                      {runError}
                    </Callout>
                  ) : null}

                  {detail.inputs.length > 0 ? (
                    <Card variant="outlined" size="medium">
                      <Form onSubmit={(e) => void handleRun(e)}>
                        <Stack gap="var(--spacing-3)">
                          <SectionHeader title={t('Workflow inputs')} />
                          <FormGrid>
                            {detail.inputs.map((input) => {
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
                                          [input.name]: checked
                                            ? 'true'
                                            : 'false',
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
                        </Stack>
                      </Form>
                    </Card>
                  ) : null}

                  {tab === 'dag' ? (
                    <Stack gap="var(--spacing-3)">
                      <WorkflowDagGraph
                        jobs={detail.jobs}
                        selectedJobId={selectedJobId}
                        onSelectJob={setSelectedJobId}
                      />
                      {selectedJobId
                        ? (() => {
                            const job = detail.jobs.find(
                              (j) => j.id === selectedJobId,
                            )
                            if (!job) return null
                            return (
                              <Card variant="outlined" size="medium">
                                <Stack gap="var(--spacing-2)">
                                  <Inline justify="space-between">
                                    <strong>{job.name || job.id}</strong>
                                    <ActionBar>
                                      <Tag size="small">{job.runsOn}</Tag>
                                      <Badge
                                        size="small"
                                        variant="tinted"
                                        tint="neutral"
                                      >
                                        {t('Steps')}: {job.steps.length}
                                      </Badge>
                                    </ActionBar>
                                  </Inline>
                                  {job.steps.map((step, index) => (
                                    <React.Fragment
                                      key={step.id ?? `${job.id}-dag-${index}`}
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
                              </Card>
                            )
                          })()
                        : null}
                    </Stack>
                  ) : tab === 'structure' ? (
                    <Card variant="outlined" size="small">
                      <Accordion
                        divided
                        multiple
                        defaultValue={detail.jobs.map((j) => j.id)}
                      >
                        {detail.jobs.map((job) => (
                          <AccordionItem
                            key={job.id}
                            value={job.id}
                            title={job.name || job.id}
                            meta={
                              <ActionBar>
                                <Tag size="small">{job.runsOn}</Tag>
                                <Badge
                                  size="small"
                                  variant="tinted"
                                  tint="neutral"
                                >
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
                      title={detail.path}
                      language="yaml"
                      lineNumbers
                      copyable
                      code={detail.rawYaml}
                    />
                  )}
                </>
              )}
            </Stack>
          </div>
        }
      />
    </>
  )
}
