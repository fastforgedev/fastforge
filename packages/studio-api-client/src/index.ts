import {
  ArtifactsApi,
  Configuration,
  ProjectsApi,
  RunsApi,
  SettingsApi,
  StoresApi,
  SystemApi,
  WorkflowsApi,
  type Artifact,
  type FetchAPI,
  type RunLogEntry,
  type RunStatus,
  type RunStep,
} from './generated';

export * from './generated';

function normalizeBaseUrl(baseUrl: string): string {
  return baseUrl.replace(/\/+$/, '');
}

export interface StudioClientOptions {
  baseUrl: string;
  token?: string;
  fetchApi?: FetchAPI;
}

export interface StudioClient {
  readonly baseUrl: string;
  readonly token: string | undefined;
  readonly config: Configuration;
  readonly system: SystemApi;
  readonly projects: ProjectsApi;
  readonly workflows: WorkflowsApi;
  readonly runs: RunsApi;
  readonly artifacts: ArtifactsApi;
  readonly settings: SettingsApi;
  readonly stores: StoresApi;
}

/**
 * Create a configured Fastforge Studio API client with automatic Bearer token authentication.
 */
export function createStudioClient(options: StudioClientOptions): StudioClient {
  const baseUrl = normalizeBaseUrl(options.baseUrl);
  const token = options.token?.trim() || undefined;

  const config = new Configuration({
    basePath: baseUrl,
    accessToken: token,
    headers: token ? { Authorization: `Bearer ${token}` } : undefined,
    fetchApi: options.fetchApi,
  });

  return {
    baseUrl,
    token,
    config,
    system: new SystemApi(config),
    projects: new ProjectsApi(config),
    workflows: new WorkflowsApi(config),
    runs: new RunsApi(config),
    artifacts: new ArtifactsApi(config),
    settings: new SettingsApi(config),
    stores: new StoresApi(config),
  };
}

export type RunStreamLogEvent = { type: 'log' } & RunLogEntry;
export type RunStreamStepUpdatedEvent = { type: 'step_updated' } & RunStep;
export type RunStreamArtifactCreatedEvent = { type: 'artifact_created' } & Artifact;
export interface RunStreamStatusEvent {
  type: 'run_status';
  run_id: string;
  status: RunStatus;
  exit_code?: number | null;
  error_message?: string | null;
}
export interface RunStreamDoneEvent {
  type: 'done';
  run_id: string;
  status: RunStatus;
}

export type RunStreamEvent =
  | RunStreamLogEvent
  | RunStreamStepUpdatedEvent
  | RunStreamArtifactCreatedEvent
  | RunStreamStatusEvent
  | RunStreamDoneEvent;

export interface SubscribeRunEventsOptions {
  baseUrl: string;
  token?: string;
  runId: string;
  onEvent: (event: RunStreamEvent) => void;
  onError?: (error: Event) => void;
}

const RUN_STREAM_EVENT_TYPES: ReadonlyArray<RunStreamEvent['type']> = [
  'log',
  'step_updated',
  'artifact_created',
  'run_status',
  'done',
];

/**
 * Subscribe to live Server-Sent Events for a Studio run.
 * Returns an unsubscribe function that closes the underlying EventSource.
 */
export function subscribeRunEvents(options: SubscribeRunEventsOptions): () => void {
  const baseUrl = normalizeBaseUrl(options.baseUrl);
  const token = options.token?.trim();
  const query = token ? `?token=${encodeURIComponent(token)}` : '';
  const url = `${baseUrl}/runs/${encodeURIComponent(options.runId)}/events${query}`;

  const source = new EventSource(url);
  let closed = false;

  const close = () => {
    if (!closed) {
      closed = true;
      source.close();
    }
  };

  for (const eventType of RUN_STREAM_EVENT_TYPES) {
    source.addEventListener(eventType, (rawEvent) => {
      if (closed) {
        return;
      }
      const messageEvent = rawEvent as MessageEvent<string>;
      try {
        const parsed = JSON.parse(messageEvent.data) as RunStreamEvent;
        options.onEvent(parsed);
        if (eventType === 'done' || parsed.type === 'done') {
          close();
        }
      } catch {
        // Ignore malformed payloads on the stream.
      }
    });
  }

  source.onerror = (event) => {
    if (!closed) {
      options.onError?.(event);
    }
  };

  return close;
}

export interface GetArtifactContentUrlOptions {
  baseUrl: string;
  token?: string;
  artifactId: string;
}

/**
 * Build a direct download URL for an artifact's binary content.
 */
export function getArtifactContentUrl(options: GetArtifactContentUrlOptions): string {
  const baseUrl = normalizeBaseUrl(options.baseUrl);
  const token = options.token?.trim();
  const query = token ? `?token=${encodeURIComponent(token)}` : '';
  return `${baseUrl}/artifacts/${encodeURIComponent(options.artifactId)}/content${query}`;
}
