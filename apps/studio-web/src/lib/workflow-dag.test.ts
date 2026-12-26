import { afterEach, describe, expect, it, vi } from 'vitest'
import type { RunLogEntry, RunStep, WorkflowJobSpec } from 'studio-api-client'
import {
  buildWorkflowDag,
  groupLogsByStep,
  validateWorkflow,
} from '#/lib/workflow-dag'

describe('workflow-dag utilities', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('layers multi-stage jobs, builds edges, and aggregates live step status', () => {
    const jobs: WorkflowJobSpec[] = [
      {
        id: 'build_mac',
        name: 'Build macOS',
        runsOn: 'macos-latest',
        needs: [],
        steps: [{ id: 's1', name: 'Package DMG', uses: null, run: 'echo dmg' }],
      },
      {
        id: 'build_win',
        name: 'Build Windows',
        runsOn: 'windows-latest',
        needs: [],
        steps: [{ id: 's2', name: 'Package EXE', uses: null, run: 'echo exe' }],
      },
      {
        id: 'release',
        name: 'Publish Release',
        runsOn: 'ubuntu-latest',
        needs: ['build_mac', 'build_win'],
        steps: [{ id: 's3', name: 'Upload', uses: null, run: 'echo upload' }],
      },
    ]

    const runSteps: RunStep[] = [
      {
        id: 'run:build_mac:0',
        runId: 'run',
        jobId: 'build_mac',
        name: 'Package DMG',
        status: 'success',
        startedAt: '2026-06-01T00:00:00Z',
        finishedAt: '2026-06-01T00:00:10Z',
      },
      {
        id: 'run:build_win:0',
        runId: 'run',
        jobId: 'build_win',
        name: 'Package EXE',
        status: 'running',
        startedAt: '2026-06-01T00:00:01Z',
        finishedAt: null,
      },
      {
        id: 'run:release:0',
        runId: 'run',
        jobId: 'release',
        name: 'Upload',
        status: 'queued',
        startedAt: null,
        finishedAt: null,
      },
    ]

    const dag = buildWorkflowDag(jobs, runSteps)
    expect(dag.layerCount).toBe(2)
    expect(dag.nodes).toHaveLength(3)
    expect(dag.edges).toHaveLength(2)

    const mac = dag.nodes.find((n) => n.id === 'build_mac')!
    const win = dag.nodes.find((n) => n.id === 'build_win')!
    const rel = dag.nodes.find((n) => n.id === 'release')!

    expect(mac.layer).toBe(0)
    expect(win.layer).toBe(0)
    expect(rel.layer).toBe(1)
    expect(mac.status).toBe('success')
    expect(win.status).toBe('running')
    expect(rel.status).toBe('queued')
    expect(rel.x).toBeGreaterThan(mac.x)
  })

  it('handles cyclic needs without infinite recursion', () => {
    const jobs: WorkflowJobSpec[] = [
      { id: 'a', name: 'A', runsOn: 'local', needs: ['b'], steps: [] },
      { id: 'b', name: 'B', runsOn: 'local', needs: ['a'], steps: [] },
    ]
    const dag = buildWorkflowDag(jobs)
    expect(dag.nodes).toHaveLength(2)
  })

  it('groups log entries by stepId and collects unscoped logs under General', () => {
    const steps: RunStep[] = [
      {
        id: 'step-1',
        runId: 'r1',
        jobId: 'build',
        name: 'Compile',
        status: 'success',
        startedAt: '2026-06-01T00:00:00Z',
        finishedAt: '2026-06-01T00:00:05Z',
      },
      {
        id: 'step-2',
        runId: 'r1',
        jobId: 'build',
        name: 'Package',
        status: 'failed',
        startedAt: '2026-06-01T00:00:05Z',
        finishedAt: '2026-06-01T00:00:08Z',
      },
    ]
    const logs: RunLogEntry[] = [
      {
        seq: 1,
        stepId: null,
        stream: 'stdout',
        level: 'info',
        message: 'Starting workflow',
        ts: '2026-06-01T00:00:00Z',
      },
      {
        seq: 2,
        stepId: 'step-1',
        stream: 'stdout',
        level: 'info',
        message: 'Compiled OK',
        ts: '2026-06-01T00:00:02Z',
      },
      {
        seq: 3,
        stepId: 'step-2',
        stream: 'stderr',
        level: 'error',
        message: 'Packaging failed',
        ts: '2026-06-01T00:00:07Z',
      },
    ]

    const groups = groupLogsByStep(steps, logs, 'General')
    expect(groups).toHaveLength(3)
    expect(groups[0]?.id).toBe('__general__')
    expect(groups[0]?.logs).toHaveLength(1)
    expect(groups[1]?.id).toBe('step-1')
    expect(groups[1]?.logs).toHaveLength(1)
    expect(groups[2]?.id).toBe('step-2')
    expect(groups[2]?.errorCount).toBe(1)
  })

  it('calls the workflow validation endpoint with Bearer auth', async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({
        valid: true,
        errors: [],
        warnings: [],
        layers: [['build'], ['publish']],
        jobCount: 2,
        stepCount: 4,
      }),
    })
    vi.stubGlobal('fetch', fetchMock)

    const res = await validateWorkflow(
      { serverUrl: 'http://127.0.0.1:4310/', token: 'secret-tok' },
      'proj-1',
      'wf-1',
    )
    expect(fetchMock).toHaveBeenCalledWith(
      'http://127.0.0.1:4310/projects/proj-1/workflows/wf-1/validate',
      expect.objectContaining({
        method: 'POST',
        headers: expect.objectContaining({
          Authorization: 'Bearer secret-tok',
        }),
      }),
    )
    expect(res.valid).toBe(true)
    expect(res.layers).toEqual([['build'], ['publish']])
  })
})
