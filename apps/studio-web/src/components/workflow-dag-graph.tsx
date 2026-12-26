import * as React from 'react'
import { Badge, Card, EmptyState, Tag } from '@dazzlabs/dazzui'
import type { RunStep, StepStatus, WorkflowJobSpec } from 'studio-api-client'
import { formatDuration, runStatusLabel, runStatusTint } from '#/lib/format'
import { useI18n } from '#/lib/i18n'
import { buildWorkflowDag } from '#/lib/workflow-dag'

function edgeStroke(status?: StepStatus): string {
  switch (status) {
    case 'success':
      return 'var(--color-status-success, #22c55e)'
    case 'failed':
      return 'var(--color-status-danger, #ef4444)'
    case 'running':
      return 'var(--color-accent, #3b82f6)'
    case 'cancelled':
      return 'var(--color-status-warning, #f59e0b)'
    default:
      return 'var(--color-border-strong, #94a3b8)'
  }
}

function nodeBorder(status?: StepStatus, selected?: boolean): string {
  if (selected) return 'var(--color-accent, #3b82f6)'
  switch (status) {
    case 'success':
      return 'var(--color-status-success, #22c55e)'
    case 'failed':
      return 'var(--color-status-danger, #ef4444)'
    case 'running':
      return 'var(--color-accent, #3b82f6)'
    case 'cancelled':
      return 'var(--color-status-warning, #f59e0b)'
    default:
      return 'var(--color-border, rgba(148, 163, 184, 0.35))'
  }
}

export interface WorkflowDagGraphProps {
  jobs: WorkflowJobSpec[]
  steps?: RunStep[]
  selectedJobId?: string | null
  onSelectJob?: (jobId: string | null) => void
}

export function WorkflowDagGraph({
  jobs,
  steps = [],
  selectedJobId = null,
  onSelectJob,
}: WorkflowDagGraphProps) {
  const { t } = useI18n()

  const layout = React.useMemo(
    () => buildWorkflowDag(jobs, steps),
    [jobs, steps],
  )

  if (layout.nodes.length === 0) {
    return (
      <Card variant="outlined" size="large">
        <EmptyState title={t('No jobs defined in this workflow.')} />
      </Card>
    )
  }

  return (
    <Card variant="outlined" size="small">
      <div
        style={{
          overflowX: 'auto',
          padding: 'var(--spacing-2)',
        }}
      >
        <div
          style={{
            position: 'relative',
            width: `${layout.width}px`,
            height: `${layout.height}px`,
            minWidth: '100%',
          }}
        >
          <svg
            width={layout.width}
            height={layout.height}
            style={{
              position: 'absolute',
              inset: 0,
              pointerEvents: 'none',
            }}
            aria-hidden="true"
          >
            <defs>
              <marker
                id="dag-arrow"
                viewBox="0 0 10 10"
                refX="8"
                refY="5"
                markerWidth="6"
                markerHeight="6"
                orient="auto-start-reverse"
              >
                <path
                  d="M 0 1.5 L 10 5 L 0 8.5 z"
                  fill="var(--color-border-strong, #94a3b8)"
                />
              </marker>
            </defs>
            {layout.edges.map((edge) => (
              <path
                key={edge.id}
                d={edge.path}
                fill="none"
                stroke={edgeStroke(edge.status)}
                strokeWidth={2}
                strokeDasharray={edge.status === 'running' ? '6 4' : undefined}
                markerEnd="url(#dag-arrow)"
              />
            ))}
          </svg>

          {layout.nodes.map((node) => {
            const isSelected = selectedJobId === node.id
            const clickable = Boolean(onSelectJob)
            return (
              <button
                key={node.id}
                type="button"
                disabled={!clickable}
                onClick={() =>
                  onSelectJob?.(isSelected ? null : node.id)
                }
                style={{
                  position: 'absolute',
                  left: `${node.x}px`,
                  top: `${node.y}px`,
                  width: `${node.width}px`,
                  height: `${node.height}px`,
                  textAlign: 'left',
                  padding: '10px 12px',
                  borderRadius: '10px',
                  border: `1.5px solid ${nodeBorder(node.status, isSelected)}`,
                  background: isSelected
                    ? 'var(--color-surface-raised, var(--color-surface))'
                    : 'var(--color-surface)',
                  boxShadow: isSelected
                    ? '0 0 0 2px color-mix(in srgb, var(--color-accent, #3b82f6) 25%, transparent)'
                    : '0 1px 2px rgba(0, 0, 0, 0.06)',
                  cursor: clickable ? 'pointer' : 'default',
                  display: 'flex',
                  flexDirection: 'column',
                  justifyContent: 'space-between',
                  gap: '6px',
                  color: 'inherit',
                }}
              >
                <div
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    gap: '6px',
                    width: '100%',
                  }}
                >
                  <strong
                    style={{
                      fontSize: '13px',
                      whiteSpace: 'nowrap',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                    }}
                    title={`${node.name} (${node.id})`}
                  >
                    {node.name}
                  </strong>
                  {node.status ? (
                    <Badge
                      size="small"
                      variant="tinted"
                      tint={runStatusTint(node.status)}
                      style={{ flexShrink: 0 }}
                    >
                      {runStatusLabel(node.status, t)}
                    </Badge>
                  ) : (
                    <Badge
                      size="small"
                      variant="tinted"
                      tint="neutral"
                      style={{ flexShrink: 0 }}
                    >
                      L{node.layer + 1}
                    </Badge>
                  )}
                </div>

                <div
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    gap: '6px',
                    fontSize: '11px',
                    color: 'var(--color-content-subtle)',
                    width: '100%',
                  }}
                >
                  <Tag size="small">{node.runsOn}</Tag>
                  <span style={{ whiteSpace: 'nowrap' }}>
                    {node.status
                      ? `${node.completedSteps}/${node.stepCount} ${t('Steps')}${
                          node.startedAt
                            ? ` · ${formatDuration(node.startedAt, node.finishedAt)}`
                            : ''
                        }`
                      : `${node.stepCount} ${t('Steps')}`}
                  </span>
                </div>
              </button>
            )
          })}
        </div>
      </div>
    </Card>
  )
}
