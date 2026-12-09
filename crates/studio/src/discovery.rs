use std::collections::HashSet;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use minact_core::workflow::{OnConfig, Step, Workflow};
use minact_core::{JobScheduler, SearchPath, WorkflowParser};

use crate::dto::{
    WorkflowDetail, WorkflowInput, WorkflowJobSpec, WorkflowStepSpec, WorkflowSummary,
};

#[derive(Debug)]
pub struct DiscoveredWorkflow {
    pub id: String,
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub source: String,
    pub parsed: Result<Workflow, String>,
}

pub fn encode_workflow_id(rel_path: &str) -> String {
    URL_SAFE_NO_PAD.encode(rel_path.as_bytes())
}

pub fn decode_workflow_id(id: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD.decode(id.as_bytes()).ok()?;
    String::from_utf8(bytes).ok()
}

pub fn search_paths() -> Vec<SearchPath> {
    let mut paths = vec![SearchPath::dir(".fastforge/workflows")];
    paths.extend(WorkflowParser::default_search_paths());
    paths
}

pub fn discover_workflows(workspace: &Path) -> Vec<DiscoveredWorkflow> {
    let mut found = Vec::new();
    for search_path in search_paths() {
        match search_path {
            SearchPath::Directory(dir) => {
                collect_dir(workspace, &workspace.join(&dir), label(&dir), &mut found);
            }
            SearchPath::File(file) => {
                let path = workspace.join(&file);
                if path.is_file() {
                    found.push(load(workspace, &path, "root".to_string()));
                }
            }
        }
    }

    let mut seen = HashSet::new();
    found.retain(|item| seen.insert(item.abs_path.clone()));
    found
}

pub fn find_workflow(workspace: &Path, workflow_id: &str) -> Option<DiscoveredWorkflow> {
    let rel = decode_workflow_id(workflow_id)?;
    discover_workflows(workspace)
        .into_iter()
        .find(|item| item.rel_path == rel)
}

impl DiscoveredWorkflow {
    pub fn to_summary(&self) -> WorkflowSummary {
        match &self.parsed {
            Ok(wf) => WorkflowSummary {
                id: self.id.clone(),
                name: display_name(wf, &self.rel_path),
                path: self.rel_path.clone(),
                source: self.source.clone(),
                triggers: triggers_of(&wf.on),
                inputs: dispatch_inputs_of(&wf.on),
                job_count: wf.jobs.len(),
                parse_error: None,
            },
            Err(err) => WorkflowSummary {
                id: self.id.clone(),
                name: file_stem(&self.rel_path),
                path: self.rel_path.clone(),
                source: self.source.clone(),
                triggers: Vec::new(),
                inputs: Vec::new(),
                job_count: 0,
                parse_error: Some(err.clone()),
            },
        }
    }

    pub fn to_detail(&self) -> WorkflowDetail {
        let raw_yaml = std::fs::read_to_string(&self.abs_path).unwrap_or_default();
        match &self.parsed {
            Ok(wf) => {
                let mut jobs: Vec<WorkflowJobSpec> = wf
                    .jobs
                    .iter()
                    .map(|(job_id, job)| WorkflowJobSpec {
                        id: job_id.clone(),
                        name: if job.name.trim().is_empty() {
                            job_id.clone()
                        } else {
                            job.name.clone()
                        },
                        runs_on: job.runs_on.clone().unwrap_or_else(|| "local".to_string()),
                        needs: job.needs.clone().unwrap_or_default(),
                        steps: job
                            .steps
                            .iter()
                            .enumerate()
                            .map(|(idx, step)| WorkflowStepSpec {
                                id: step.id.clone(),
                                name: Some(step_label(idx, step)),
                                uses: step.uses.clone(),
                                run: step.run.clone(),
                            })
                            .collect(),
                    })
                    .collect();

                if let Ok(layers) = JobScheduler::new(wf).resolve_parallel_layers() {
                    let order: std::collections::BTreeMap<&str, usize> = layers
                        .iter()
                        .flatten()
                        .enumerate()
                        .map(|(pos, id)| (id.as_str(), pos))
                        .collect();
                    jobs.sort_by(|a, b| {
                        let rank = |id: &str| order.get(id).copied().unwrap_or(usize::MAX);
                        rank(&a.id).cmp(&rank(&b.id)).then_with(|| a.id.cmp(&b.id))
                    });
                } else {
                    jobs.sort_by(|a, b| a.id.cmp(&b.id));
                }

                WorkflowDetail {
                    id: self.id.clone(),
                    name: display_name(wf, &self.rel_path),
                    path: self.rel_path.clone(),
                    source: self.source.clone(),
                    triggers: triggers_of(&wf.on),
                    inputs: dispatch_inputs_of(&wf.on),
                    jobs,
                    raw_yaml,
                    parse_error: None,
                }
            }
            Err(err) => WorkflowDetail {
                id: self.id.clone(),
                name: file_stem(&self.rel_path),
                path: self.rel_path.clone(),
                source: self.source.clone(),
                triggers: Vec::new(),
                inputs: Vec::new(),
                jobs: Vec::new(),
                raw_yaml,
                parse_error: Some(err.clone()),
            },
        }
    }
}

fn label(dir: &str) -> String {
    dir.split('/').next().unwrap_or(dir).to_string()
}

fn collect_dir(workspace: &Path, dir: &Path, source: String, out: &mut Vec<DiscoveredWorkflow>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("yml") | Some("yaml")
                )
        })
        .collect();
    paths.sort();
    for path in paths {
        out.push(load(workspace, &path, source.clone()));
    }
}

fn load(workspace: &Path, path: &Path, source: String) -> DiscoveredWorkflow {
    let rel_path = relative_to(workspace, path);
    DiscoveredWorkflow {
        id: encode_workflow_id(&rel_path),
        rel_path,
        abs_path: path.to_path_buf(),
        source,
        parsed: WorkflowParser::parse_file(path).map_err(|err| err.to_string()),
    }
}

fn relative_to(workspace: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(workspace).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn display_name(workflow: &Workflow, rel_path: &str) -> String {
    if workflow.name.trim().is_empty() {
        file_stem(rel_path)
    } else {
        workflow.name.clone()
    }
}

fn file_stem(rel_path: &str) -> String {
    rel_path
        .rsplit('/')
        .next()
        .unwrap_or(rel_path)
        .rsplit_once('.')
        .map(|(stem, _)| stem.to_string())
        .unwrap_or_else(|| rel_path.to_string())
}

fn step_label(index: usize, step: &Step) -> String {
    if !step.name.trim().is_empty() {
        return step.name.clone();
    }
    if let Some(uses) = &step.uses {
        return uses.clone();
    }
    if let Some(run) = &step.run
        && let Some(first) = run.lines().find(|line| !line.trim().is_empty())
    {
        return first.trim().to_string();
    }
    format!("Step {}", index + 1)
}

fn triggers_of(on: &OnConfig) -> Vec<String> {
    let mut triggers = Vec::new();
    if on.push.is_some() {
        triggers.push("push".to_string());
    }
    if on.pull_request.is_some() {
        triggers.push("pull_request".to_string());
    }
    if on.release.is_some() {
        triggers.push("release".to_string());
    }
    if on.workflow_dispatch.is_some() {
        triggers.push("workflow_dispatch".to_string());
    }
    if on.schedule.is_some() {
        triggers.push("schedule".to_string());
    }
    let mut extra: Vec<String> = on.extra.keys().cloned().collect();
    extra.sort();
    triggers.extend(extra);
    triggers
}

fn dispatch_inputs_of(on: &OnConfig) -> Vec<WorkflowInput> {
    let Some(dispatch) = &on.workflow_dispatch else {
        return Vec::new();
    };
    let Some(inputs) = &dispatch.inputs else {
        return Vec::new();
    };
    let mut result: Vec<WorkflowInput> = inputs
        .iter()
        .map(|(name, input)| WorkflowInput {
            name: name.clone(),
            description: if input.description.is_empty() {
                None
            } else {
                Some(input.description.clone())
            },
            required: input.required,
            default_value: input.default.clone(),
            input_type: input
                .input_type
                .clone()
                .unwrap_or_else(|| "string".to_string()),
            options: Vec::new(),
        })
        .collect();
    result.sort_by(|a, b| a.name.cmp(&b.name));
    result
}
