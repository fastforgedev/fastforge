import type {
  RunLogEntry,
  RunStep,
  StepStatus,
  WorkflowJobSpec,
} from 'studio-api-client'
import type { ConnectionCredentials } from '#/lib/bootstrap'

export interface WorkflowValidationResponse {
  valid: boolean
  errors: string[]
  warnings: string[]
  layers: string[][]
  jobCount: number
  stepCount: number
}

export interface DagNode {
  id: string
  name: string
  runsOn: string
  needs: string[]
  stepCount: number
  completedSteps: number
  layer: number
  row: number
  x: number
  y: number
  width: number
  height: number
  status?: StepStatus
  startedAt?: string | null
  finishedAt?: string | null
}

export interface DagEdge {
  id: string
  from: string
  to: string
  path: string
  status?: StepStatus
}

export interface WorkflowDagLayout {
  nodes: DagNode[]
  edges: DagEdge[]
  layerCount: number
  width: number
  height: number
}

export interface StepLogGroup {
  id: string
  jobId: string | null
  name: string
  status: StepStatus | null
  startedAt?: string | null
  finishedAt?: string | null
  logs: RunLogEntry[]
  errorCount: number
}

const NODE_WIDTH = 228
const NODE_HEIGHT = 86
const COL_GAP = 72
const ROW_GAP = 18
const PAD_X = 20
const PAD_Y = 20

function aggregateJobStatus(steps: RunStep[]): StepStatus | undefined {
  if (steps.length === 0) return undefined
  if (steps.some((s) => s.status === 'failed')) return 'failed'
  if (steps.some((s) => s.status === 'cancelled')) return 'cancelled'
  if (steps.some((s) => s.status === 'running')) return 'running'
  if (steps.some((s) => s.status === 'queued')) return 'queued'
  if (steps.every((s) => s.status === 'skipped')) return 'skipped'
  if (steps.every((s) => s.status === 'success' || s.status === 'skipped')) {
    return 'success'
  }
  return 'queued'
}

function aggregateTimestamps(steps: RunStep[]): {
  startedAt: string | null
  finishedAt: string | null
} {
  let minStart: number | null = null
  let minStartIso: string | null = null
  let maxEnd: number | null = null
  let maxEndIso: string | null = null
  let allFinished = steps.length > 0

  for (const step of steps) {
    if (step.startedAt) {
      const ts = new Date(step.startedAt).getTime()
      if (!Number.isNaN(ts) && (minStart === null || ts < minStart)) {
        minStart = ts
        minStartIso = step.startedAt
      }
    }
    if (step.finishedAt) {
      const ts = new Date(step.finishedAt).getTime()
      if (!Number.isNaN(ts) && (maxEnd === null || ts > maxEnd)) {
        maxEnd = ts
        maxEndIso = step.finishedAt
      }
    } else if (step.status === 'running' || step.status === 'queued') {
      allFinished = false
    }
  }

  return {
    startedAt: minStartIso,
    finishedAt: allFinished ? maxEndIso : null,
  }
}

/**
 * Computes a deterministic layered DAG layout from `job.needs` and optionally
 * attaches live execution status & duration from `RunStep[]`.
 */
export function buildWorkflowDag(
  jobs: WorkflowJobSpec[],
  runSteps: RunStep[] = [],
): WorkflowDagLayout {
  if (jobs.length === 0) {
    return { nodes: [], edges: [], layerCount: 0, width: 0, height: 0 }
  }

  const jobMap = new Map<string, WorkflowJobSpec>()
  for (const job of jobs) {
    jobMap.set(job.id, job)
  }

  const stepsByJob = new Map<string, RunStep[]>()
  for (const step of runSteps) {
    const bucket = stepsByJob.get(step.jobId) ?? []
    bucket.push(step)
    stepsByJob.set(step.jobId, bucket)
  }

  // Compute longest-path layer depth for each job, guarding against cycles.
  const layerMemo = new Map<string, number>()
  const computeLayer = (id: string, visiting: Set<string>): number => {
    const cached = layerMemo.get(id)
    if (cached !== undefined) return cached
    if (visiting.has(id)) return 0
    visiting.add(id)

    const job = jobMap.get(id)
    let depth = 0
    if (job) {
      for (const dep of job.needs) {
        if (jobMap.has(dep) && dep !== id) {
          depth = Math.max(depth, computeLayer(dep, visiting) + 1)
        }
      }
    }
    visiting.delete(id)
    layerMemo.set(id, depth)
    return depth
  }

  const columns = new Map<number, WorkflowJobSpec[]>()
  let maxLayer = 0
  for (const job of jobs) {
    const layer = computeLayer(job.id, new Set())
    maxLayer = Math.max(maxLayer, layer)
    const col = columns.get(layer) ?? []
    col.push(job)
    columns.set(layer, col)
  }

  const nodes: DagNode[] = []
  const nodeById = new Map<string, DagNode>()
  let maxRows = 0

  for (let layer = 0; layer <= maxLayer; layer += 1) {
    const colJobs = columns.get(layer) ?? []
    maxRows = Math.max(maxRows, colJobs.length)
    colJobs.forEach((job, row) => {
      const liveSteps = stepsByJob.get(job.id) ?? []
      const status = aggregateJobStatus(liveSteps)
      const { startedAt, finishedAt } = aggregateTimestamps(liveSteps)
      const completedSteps = liveSteps.filter(
        (s) => s.status === 'success' || s.status === 'skipped',
      ).length

      const node: DagNode = {
        id: job.id,
        name: job.name || job.id,
        runsOn: job.runsOn || 'local',
        needs: job.needs,
        stepCount: Math.max(job.steps.length, liveSteps.length),
        completedSteps,
        layer,
        row,
        x: PAD_X + layer * (NODE_WIDTH + COL_GAP),
        y: PAD_Y + row * (NODE_HEIGHT + ROW_GAP),
        width: NODE_WIDTH,
        height: NODE_HEIGHT,
        status,
        startedAt,
        finishedAt,
      }
      nodes.push(node)
      nodeById.set(node.id, node)
    })
  }

  const edges: DagEdge[] = []
  for (const node of nodes) {
    for (const dep of node.needs) {
      const src = nodeById.get(dep)
      if (!src || src.id === node.id) continue
      const x1 = src.x + src.width
      const y1 = src.y + src.height / 2
      const x2 = node.x
      const y2 = node.y + node.height / 2
      const dx = Math.max(28, (x2 - x1) * 0.5)
      const path = `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`
      edges.push({
        id: `${src.id}->${node.id}`,
        from: src.id,
        to: node.id,
        path,
        status: src.status,
      })
    }
  }

  const layerCount = maxLayer + 1
  const width =
    PAD_X * 2 + layerCount * NODE_WIDTH + Math.max(0, layerCount - 1) * COL_GAP
  const height =
    PAD_Y * 2 + maxRows * NODE_HEIGHT + Math.max(0, maxRows - 1) * ROW_GAP

  return { nodes, edges, layerCount, width, height }
}

/**
 * Groups streaming log lines by `stepId`, preserving step execution order and
 * placing unscoped log lines into a leading general bucket when present.
 */
export function groupLogsByStep(
  steps: RunStep[],
  logs: RunLogEntry[],
  generalLabel = 'General',
): StepLogGroup[] {
  const byStep = new Map<string, RunLogEntry[]>()
  const unscoped: RunLogEntry[] = []
  const knownStepIds = new Set(steps.map((s) => s.id))

  for (const entry of logs) {
    if (entry.stepId && knownStepIds.has(entry.stepId)) {
      const bucket = byStep.get(entry.stepId) ?? []
      bucket.push(entry)
      byStep.set(entry.stepId, bucket)
    } else {
      unscoped.push(entry)
    }
  }

  const groups: StepLogGroup[] = []
  if (unscoped.length > 0) {
    groups.push({
      id: '__general__',
      jobId: null,
      name: generalLabel,
      status: null,
      logs: unscoped,
      errorCount: unscoped.filter(
        (l) => l.stream === 'stderr' || l.level === 'error',
      ).length,
    })
  }

  for (const step of steps) {
    const stepLogs = byStep.get(step.id) ?? []
    groups.push({
      id: step.id,
      jobId: step.jobId,
      name: step.name,
      status: step.status,
      startedAt: step.startedAt,
      finishedAt: step.finishedAt,
      logs: stepLogs,
      errorCount: stepLogs.filter(
        (l) => l.stream === 'stderr' || l.level === 'error',
      ).length,
    })
  }

  return groups
}

export async function validateWorkflow(
  credentials: ConnectionCredentials,
  projectId: string,
  workflowId: string,
  rawYaml?: string,
): Promise<WorkflowValidationResponse> {
  const baseUrl = credentials.serverUrl.replace(/\/+$/, '')
  const resp = await fetch(
    `${baseUrl}/projects/${encodeURIComponent(projectId)}/workflows/${encodeURIComponent(workflowId)}/validate`,
    {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${credentials.token}`,
        'Content-Type': 'application/json',
        Accept: 'application/json',
      },
      body: JSON.stringify(rawYaml !== undefined ? { rawYaml } : {}),
    },
  )
  if (!resp.ok) {
    let detail = `${resp.status} ${resp.statusText}`
    try {
      const body = (await resp.json()) as { message?: string }
      if (body.message) detail = body.message
    } catch {
      // ignore non-JSON body
    }
    throw new Error(detail)
  }
  return (await resp.json()) as WorkflowValidationResponse
}
