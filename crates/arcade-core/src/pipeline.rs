use crate::{Arcade, CoreError};
use arcade_contract::{
    ImplementationStatus, PrivacyClass, ResultStatus, ToolManifest, ToolRequest, ToolValue,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use thiserror::Error;

/// A versioned DAG. Stage outputs are references; file content never enters the
/// pipeline definition or frontend IPC as a large serialized buffer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pipeline {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub version: u32,
    pub nodes: Vec<PipelineNode>,
    pub output_nodes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineNode {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkNode>,
    pub inputs: Vec<InputSource>,
    #[serde(default)]
    pub options: Value,
}

/// Peer identity is pinned to the action version that the user saved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkNode {
    pub app: String,
    pub action: String,
    pub version: u32,
}

#[derive(Debug, Clone)]
pub struct StageInfo {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub effects: Vec<String>,
    pub interactive: bool,
    pub required_inputs: usize,
}

impl PipelineNode {
    pub fn describe(&self, runtime: &Arcade) -> Result<StageInfo, PipelineError> {
        if is_logic(&self.tool_id) && self.link.is_none() {
            return Ok(logic_info(&self.tool_id));
        }
        if let Some(link) = &self.link {
            if !self.tool_id.is_empty() || link.app == arcade_link::ids::BOX || link.version == 0 {
                return Err(PipelineError::StageFailed(
                    self.id.clone(),
                    "invalid Link node identity".into(),
                ));
            }
            let (_, action) = crate::link::consumer::peer_action(runtime, &link.app, &link.action)
                .ok_or_else(|| {
                    PipelineError::StageFailed(
                        self.id.clone(),
                        format!(
                            "{} is not installed, enabled, or available",
                            arcade_link::manifest::app_name(&link.app)
                        ),
                    )
                })?;
            if action.version != link.version {
                return Err(PipelineError::StageFailed(
                    self.id.clone(),
                    format!(
                        "Needs repair: {} action version changed from {} to {}",
                        link.action, link.version, action.version
                    ),
                ));
            }
            return Ok(StageInfo {
                required_inputs: usize::from(!action.accepts.is_empty()),
                inputs: action.accepts,
                outputs: action.produces,
                effects: action.effects,
                interactive: action.interactive,
            });
        }
        let tool = runtime
            .list_tools()
            .into_iter()
            .find(|t| t.id == self.tool_id)
            .ok_or_else(|| PipelineError::UnknownTool(self.tool_id.clone()))?;
        if tool.id.starts_with("arcade.pipeline.") {
            return Err(PipelineError::StageFailed(
                self.id.clone(),
                "nested saved pipelines are not supported".into(),
            ));
        }
        let required_inputs = tool
            .ui
            .as_ref()
            .map(|ui| {
                ui.input.min_items.unwrap_or(match ui.input.kind {
                    arcade_contract::UiInputKind::None | arcade_contract::UiInputKind::Folder => 0,
                    _ => 1,
                }) as usize
            })
            .unwrap_or_else(|| usize::from(!tool.inputs.is_empty()));
        Ok(StageInfo {
            inputs: tool.inputs.clone(),
            outputs: tool.outputs.clone(),
            effects: crate::link::effects(&tool),
            interactive: false,
            required_inputs,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputSource {
    External {
        index: usize,
    },
    Node {
        #[serde(rename = "nodeId")]
        node_id: String,
        #[serde(rename = "outputIndex")]
        output_index: usize,
    },
}

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error("duplicate stage ID {0}")]
    DuplicateStage(String),
    #[error("pipeline must expose at least one output stage")]
    NoOutputs,
    #[error("unknown stage {0}")]
    UnknownStage(String),
    #[error("unknown tool {0}")]
    UnknownTool(String),
    #[error("stage {0} requires at least one tool input")]
    MissingInputs(String),
    #[error("stage {stage} requires at least {required} tool inputs")]
    TooFewInputs { stage: String, required: usize },
    #[error("cycle in pipeline")]
    Cycle,
    #[error("incompatible connection from {from} ({output_type}) to {to} ({input_types:?})")]
    TypeMismatch {
        from: String,
        to: String,
        output_type: String,
        input_types: Vec<String>,
    },
    #[error("pipeline cancelled")]
    Cancelled,
    #[error("stage {0}: {1}")]
    Execution(String, #[source] CoreError),
    #[error("stage {0} produced no output")]
    MissingOutput(String),
    #[error("pipeline external input {0} is missing")]
    MissingExternal(usize),
    #[error(
        "stage {stage} uses sensitive option {key}; password controls cannot be saved in pipelines"
    )]
    SensitiveOption { stage: String, key: String },
    #[error("stage {0} failed: {1}")]
    StageFailed(String, String),
    #[error("interactive stage {0} must be the first stage")]
    InteractivePosition(String),
    #[error("Confirm pipeline effects before running: {0}")]
    NeedsConfirmation(String),
}

impl Pipeline {
    pub fn validate<'a>(
        &'a self,
        runtime: &Arcade,
    ) -> Result<Vec<&'a PipelineNode>, PipelineError> {
        if self.output_nodes.is_empty() {
            return Err(PipelineError::NoOutputs);
        }
        let tools = runtime.list_tools();
        let mut by_id = HashMap::new();
        for node in &self.nodes {
            if by_id.insert(node.id.as_str(), node).is_some() {
                return Err(PipelineError::DuplicateStage(node.id.clone()));
            }
            let description = node.describe(runtime)?;
            if node.tool_id == LOGIC_IF && node.link.is_none() {
                Test::of(node)?;
            }
            if node.link.is_none() {
                match node.tool_id.as_str() {
                    LOGIC_SAVE | LOGIC_MOVE => {
                        save_folder(node)?;
                    }
                    LOGIC_APPEND => {
                        append_file(node)?;
                    }
                    _ => {}
                }
            }
            let required_inputs = description.required_inputs;
            if node.inputs.len() < required_inputs {
                return Err(if required_inputs == 1 {
                    PipelineError::MissingInputs(node.id.clone())
                } else {
                    PipelineError::TooFewInputs {
                        stage: node.id.clone(),
                        required: required_inputs,
                    }
                });
            }
            if let Some(controls) = tools
                .iter()
                .find(|t| t.id == node.tool_id)
                .and_then(|tool| tool.ui.as_ref().map(|ui| &ui.controls))
            {
                if let Some(key) = controls
                    .iter()
                    .filter(|control| control.kind == arcade_contract::UiControlKind::Password)
                    .map(|control| control.key.as_str())
                    .find(|key| node.options.get(*key).is_some())
                {
                    return Err(PipelineError::SensitiveOption {
                        stage: node.id.clone(),
                        key: key.to_owned(),
                    });
                }
            }
        }
        for id in &self.output_nodes {
            if !by_id.contains_key(id.as_str()) {
                return Err(PipelineError::UnknownStage(id.clone()));
            }
        }
        let mut ordered = Vec::new();
        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();
        for node in &self.nodes {
            visit(node, &by_id, &mut visiting, &mut visited, &mut ordered)?;
        }
        for (position, node) in ordered.iter().enumerate() {
            if node.describe(runtime)?.interactive
                && (position != 0 || self.nodes.first().map(|n| &n.id) != Some(&node.id))
            {
                return Err(PipelineError::InteractivePosition(node.id.clone()));
            }
            for input in &node.inputs {
                if let InputSource::Node {
                    node_id,
                    output_index,
                } = input
                {
                    let source = by_id
                        .get(node_id.as_str())
                        .ok_or_else(|| PipelineError::UnknownStage(node_id.clone()))?;
                    // A logic block takes anything and passes on the type of what feeds it; a value that comes
                    // from the flow's own input is only known when it runs.
                    let Some(output_type) =
                        resolved_output(source, *output_index, &by_id, runtime)?
                    else {
                        continue;
                    };
                    if is_logic(&node.tool_id) && node.link.is_none() {
                        continue;
                    }
                    let to = node.describe(runtime)?;
                    if !to.inputs.iter().any(|input_type| {
                        connection_compatible(
                            &output_type,
                            input_type,
                            source.link.is_some() || node.link.is_some(),
                        )
                    }) {
                        return Err(PipelineError::TypeMismatch {
                            from: source.id.clone(),
                            to: node.id.clone(),
                            output_type,
                            input_types: to.inputs.clone(),
                        });
                    }
                }
            }
        }
        Ok(ordered)
    }

    pub fn effects(&self, runtime: &Arcade) -> Result<Vec<String>, PipelineError> {
        let mut effects = std::collections::BTreeSet::new();
        for node in self.validate(runtime)? {
            effects.extend(node.describe(runtime)?.effects);
        }
        Ok(effects.into_iter().collect())
    }

    pub(crate) fn confirm_effects(&self, runtime: &Arcade) -> Result<(), PipelineError> {
        use sha2::{Digest, Sha256};
        let effects = self.effects(runtime)?;
        if !effects.iter().any(|e| {
            matches!(
                e.as_str(),
                "sends-to-device" | "network" | "executes-commands"
            )
        }) {
            return Ok(());
        }
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&(self, &effects))
                    .map_err(|e| PipelineError::StageFailed(self.id.clone(), e.to_string()))?
            )
        );
        let key = format!("pipeline_effect_approval.{}", self.id);
        if runtime.storage().setting(&key).ok().flatten().as_deref() == Some(&fingerprint) {
            return Ok(());
        }
        if !runtime
            .pipeline_confirmation
            .get()
            .is_some_and(|confirm| confirm(self, &effects))
        {
            return Err(PipelineError::NeedsConfirmation(effects.join(", ")));
        }
        runtime
            .storage()
            .set_setting(&key, &fingerprint)
            .map_err(|e| PipelineError::StageFailed(self.id.clone(), e.to_string()))?;
        Ok(())
    }

    pub fn run(
        &self,
        runtime: &Arcade,
        external: Vec<ToolValue>,
        cancelled: &AtomicBool,
    ) -> Result<HashMap<String, Vec<ToolValue>>, PipelineError> {
        let order = self.validate(runtime)?;
        // Check every external input and local engine before opening any peer UI.
        for node in &order {
            let info = node.describe(runtime)?;
            for source in &node.inputs {
                if let InputSource::External { index } = source {
                    let input = external
                        .get(*index)
                        .ok_or(PipelineError::MissingExternal(*index))?;
                    let passes_through = is_logic(&node.tool_id) && node.link.is_none();
                    if !passes_through
                        && !info.inputs.iter().any(|accepted| {
                            connection_compatible(&input.mime, accepted, node.link.is_some())
                        })
                    {
                        return Err(PipelineError::TypeMismatch {
                            from: "external input".into(),
                            to: node.id.clone(),
                            output_type: input.mime.clone(),
                            input_types: info.inputs,
                        });
                    }
                }
            }
            if node.link.is_none() && !is_logic(&node.tool_id) {
                let tool = runtime
                    .list_tools()
                    .into_iter()
                    .find(|t| t.id == node.tool_id)
                    .ok_or_else(|| PipelineError::UnknownTool(node.tool_id.clone()))?;
                if tool.status != arcade_contract::ImplementationStatus::Implemented {
                    return Err(PipelineError::StageFailed(
                        node.id.clone(),
                        "tool is unavailable".into(),
                    ));
                }
                let cache = crate::link::load_provider_cache(runtime)
                    .unwrap_or_else(|| crate::link::probe_for(runtime, &tool));
                if let Some(reason) = crate::link::missing_provider(&tool, Some(&cache)) {
                    return Err(PipelineError::StageFailed(node.id.clone(), reason));
                }
            }
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(PipelineError::Cancelled);
        }
        self.confirm_effects(runtime)?;
        let mut workspace =
            Workspace::new(runtime).map_err(|e| PipelineError::StageFailed(self.id.clone(), e))?;
        // Blocks work on copies of the flow's input files. Rename and Move act on the file the copy came from.
        let mut originals: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut external = external
            .into_iter()
            .map(|v| {
                let original = file_path(runtime, &v);
                let kept = workspace.keep(v, cancelled, false)?;
                if let (Some(original), Some(copy)) = (original, file_path(runtime, &kept)) {
                    originals.insert(copy, original);
                }
                Ok(Some(kept))
            })
            .collect::<Result<Vec<_>, String>>()
            .map_err(|e| PipelineError::StageFailed(self.id.clone(), e))?;
        // Uses left of each value (`None` = external input). A value is moved
        // to its last consumer instead of cloned, so a long text chain holds
        // one or two copies rather than one per stage. Final outputs are
        // never released.
        let mut uses: HashMap<(Option<&str>, usize), usize> = HashMap::new();
        for source in order.iter().flat_map(|node| &node.inputs) {
            let key = match source {
                InputSource::External { index } => (None, *index),
                InputSource::Node {
                    node_id,
                    output_index,
                } => (Some(node_id.as_str()), *output_index),
            };
            *uses.entry(key).or_default() += 1;
        }
        let kept: HashSet<&str> = self.output_nodes.iter().map(String::as_str).collect();
        let mut take = |key, slot: &mut Option<ToolValue>| take_use(&mut uses, &kept, key, slot);
        let mut results: HashMap<String, Vec<Option<ToolValue>>> = HashMap::new();
        // Outputs on a branch that was not taken. A block fed by one is skipped (a Merge only when all its inputs
        // are), and so are the blocks after it.
        let mut skipped: HashSet<(String, usize)> = HashSet::new();
        for node in order {
            if cancelled.load(Ordering::Relaxed) {
                return Err(PipelineError::Cancelled);
            }
            let logic = node.link.is_none() && is_logic(&node.tool_id);
            let is_skipped = |source: &InputSource| match source {
                InputSource::Node {
                    node_id,
                    output_index,
                } => skipped.contains(&(node_id.clone(), *output_index)),
                InputSource::External { .. } => false,
            };
            let merge = logic && node.tool_id == LOGIC_MERGE;
            let skip = if merge {
                !node.inputs.is_empty() && node.inputs.iter().all(is_skipped)
            } else {
                node.inputs.iter().any(is_skipped)
            };
            if skip {
                for index in 0..node.describe(runtime)?.outputs.len().max(1) {
                    skipped.insert((node.id.clone(), index));
                }
                continue;
            }
            let live: Vec<&InputSource> = node.inputs.iter().filter(|s| !is_skipped(s)).collect();
            let inputs = live
                .into_iter()
                .map(|source| match source {
                    InputSource::External { index } => external
                        .get_mut(*index)
                        .and_then(|slot| take((None, *index), slot))
                        .ok_or(PipelineError::MissingExternal(*index)),
                    InputSource::Node {
                        node_id,
                        output_index,
                    } => results
                        .get_mut(node_id)
                        .and_then(|v| v.get_mut(*output_index))
                        .and_then(|slot| take((Some(node_id.as_str()), *output_index), slot))
                        .ok_or_else(|| PipelineError::MissingOutput(node_id.clone())),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if logic {
                let value = inputs
                    .into_iter()
                    .next()
                    .ok_or_else(|| PipelineError::MissingInputs(node.id.clone()))?;
                let outputs = match node.tool_id.as_str() {
                    LOGIC_IF => {
                        let holds = Test::of(node)?.holds(&Subject::of(runtime, &value));
                        skipped.insert((node.id.clone(), usize::from(holds)));
                        if holds {
                            vec![Some(value), None]
                        } else {
                            vec![None, Some(value)]
                        }
                    }
                    LOGIC_WAIT => {
                        let seconds = node
                            .options
                            .get("seconds")
                            .and_then(Value::as_u64)
                            .unwrap_or(0)
                            .min(MAX_WAIT_SECONDS);
                        let until =
                            std::time::Instant::now() + std::time::Duration::from_secs(seconds);
                        while std::time::Instant::now() < until {
                            if cancelled.load(Ordering::Relaxed) {
                                return Err(PipelineError::Cancelled);
                            }
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                        vec![Some(value)]
                    }
                    LOGIC_SAVE => vec![Some(save(runtime, node, &value)?)],
                    LOGIC_RENAME => vec![Some(rename(runtime, node, &value, &originals)?)],
                    LOGIC_MOVE => vec![Some(move_to(runtime, node, &value, &originals)?)],
                    LOGIC_APPEND => {
                        append(runtime, node, &value)?;
                        vec![Some(value)]
                    }
                    LOGIC_NOTIFY | LOGIC_OPEN => {
                        act(runtime, node, &value)?;
                        vec![Some(value)]
                    }
                    _ => vec![Some(value)],
                };
                results.insert(node.id.clone(), outputs);
                continue;
            }
            let outputs = if let Some(link) = &node.link {
                let mut request =
                    arcade_link::InvokeRequest::new(&link.action, arcade_link::ids::BOX)
                        .options(node.options.clone());
                request.version = Some(link.version);
                let handoff = arcade_link::Handoff::create(
                    &arcade_link::Locations::discover(),
                    arcade_link::ids::BOX,
                )
                .map_err(|e| PipelineError::StageFailed(node.id.clone(), e.to_string()))?;
                for input in &inputs {
                    let mut content = crate::link::consumer::output_content(runtime, input)
                        .map_err(|e| PipelineError::StageFailed(node.id.clone(), e.to_string()))?;
                    if !content.all_paths().is_empty() {
                        let path = runtime.grants().resolve(&input.value).map_err(|e| {
                            PipelineError::StageFailed(node.id.clone(), e.to_string())
                        })?;
                        let destination = handoff.dir().join(format!(
                            "{}-{}",
                            uuid::Uuid::new_v4(),
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ));
                        copy_file(
                            runtime.grants().open_scoped(&input.value).map_err(|e| {
                                PipelineError::StageFailed(node.id.clone(), e.to_string())
                            })?,
                            &destination,
                            cancelled,
                        )
                        .map_err(|e| PipelineError::StageFailed(node.id.clone(), e))?;
                        content.path = Some(destination.to_string_lossy().into_owned());
                        content.owner = Some(arcade_link::ids::BOX.into());
                    }
                    request.inputs.push(content);
                }
                let result = crate::link::consumer::invoke(runtime, &link.app, request, cancelled)
                    .map_err(|e| {
                        if e.code == arcade_link::ErrorCode::Cancelled {
                            PipelineError::Cancelled
                        } else {
                            PipelineError::StageFailed(
                                node.id.clone(),
                                e.user_message(arcade_link::manifest::app_name(&link.app)),
                            )
                        }
                    })?;
                let info = node.describe(runtime)?;
                let mut outputs = Vec::new();
                for content in result.outputs {
                    if !arcade_link::content::accepts_content(&info.outputs, &content) {
                        return Err(PipelineError::StageFailed(
                            node.id.clone(),
                            "peer returned an undeclared output type".into(),
                        ));
                    }
                    outputs.extend(
                        workspace
                            .receive(content, cancelled)
                            .map_err(|e| PipelineError::StageFailed(node.id.clone(), e))?,
                    );
                }
                outputs
            } else {
                // A node's directory destination belongs to this job. Persistent
                // folder grants are never serialized or used as intermediate output.
                let mut options = node.options.clone();
                if let Some(object) = options.as_object_mut() {
                    object.insert(
                        "destinationGrant".into(),
                        serde_json::json!(workspace.directory),
                    );
                }
                let result = runtime
                    .run_tool_with_cancel(
                        ToolRequest {
                            tool_id: node.tool_id.clone(),
                            inputs,
                            options,
                        },
                        cancelled,
                    )
                    .map_err(|e| PipelineError::Execution(node.id.clone(), e))?;
                if result.status == ResultStatus::Error {
                    return Err(PipelineError::StageFailed(
                        node.id.clone(),
                        result.message.unwrap_or_default(),
                    ));
                }
                result
                    .outputs
                    .into_iter()
                    .map(|v| workspace.keep(v, cancelled, true))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| PipelineError::StageFailed(node.id.clone(), e))?
            };
            results.insert(node.id.clone(), outputs.into_iter().map(Some).collect());
        }
        let mut published: HashMap<String, Vec<ToolValue>> = HashMap::new();
        let mut created: Vec<crate::SelectedFile> = Vec::new();
        let publishing = (|| -> Result<(), String> {
            for id in &self.output_nodes {
                let mut values = Vec::new();
                let Some(slots) = results.get(id) else {
                    // A final block on a branch that was not taken.
                    published.insert(id.clone(), values);
                    continue;
                };
                for value in slots.iter().flatten() {
                    if value.kind == arcade_contract::ValueKind::Artifact {
                        let path = runtime
                            .grants()
                            .resolve(&value.value)
                            .map_err(|e| e.to_string())?;
                        let file = runtime
                            .publish_staged_output(
                                None,
                                &path,
                                path.file_name()
                                    .unwrap_or_default()
                                    .to_str()
                                    .unwrap_or("pipeline-output"),
                                cancelled,
                            )
                            .map_err(|e| e.to_string())?;
                        values.push(file.as_tool_value());
                        created.push(file);
                    } else {
                        values.push(value.clone());
                    }
                }
                published.insert(id.clone(), values);
            }
            Ok(())
        })();
        if let Err(error) = publishing {
            for file in created {
                if let Ok(path) = runtime.grants().resolve(&file.token) {
                    let _ = std::fs::remove_file(path);
                }
                runtime.grants().revoke(&file.token);
            }
            return Err(if cancelled.load(Ordering::Relaxed) {
                PipelineError::Cancelled
            } else {
                PipelineError::StageFailed(self.id.clone(), error)
            });
        }
        Ok(published)
    }
}

/// A value for one consumer: moved out on its last use (unless it is a
/// final output), cloned before that.
fn take_use<'a>(
    uses: &mut HashMap<(Option<&'a str>, usize), usize>,
    kept: &HashSet<&str>,
    key: (Option<&'a str>, usize),
    slot: &mut Option<ToolValue>,
) -> Option<ToolValue> {
    let left = uses.get_mut(&key).map(|left| {
        *left -= 1;
        *left
    });
    match (left, key.0) {
        (Some(0), Some(id)) if kept.contains(id) => slot.clone(),
        (Some(0), _) => slot.take(),
        _ => slot.clone(),
    }
}

/// All intermediates and their grants end with this run, including failures.
struct Workspace<'a> {
    runtime: &'a Arcade,
    root: tempfile::TempDir,
    directory: String,
    grants: Vec<String>,
}
impl<'a> Workspace<'a> {
    fn new(runtime: &'a Arcade) -> Result<Self, String> {
        let root = tempfile::Builder::new()
            .prefix("pipeline-job-")
            .tempdir_in(runtime.artifact_staging_root())
            .map_err(|e| e.to_string())?;
        let directory = runtime
            .grants()
            .grant_output_directory(root.path())
            .map_err(|e| e.to_string())?
            .token;
        Ok(Self {
            runtime,
            root,
            directory,
            grants: vec![],
        })
    }
    fn keep(
        &mut self,
        value: ToolValue,
        cancel: &AtomicBool,
        owned: bool,
    ) -> Result<ToolValue, String> {
        use arcade_contract::ValueKind;
        if !matches!(value.kind, ValueKind::Artifact | ValueKind::File)
            || value.mime == "folder/reference"
        {
            return Ok(value);
        }
        let mut selected = None;
        let token = if value.kind == ValueKind::File {
            selected = Some(
                self.runtime
                    .grants()
                    .grant(std::path::Path::new(&value.value))
                    .map_err(|e| e.to_string())?,
            );
            self.grants.push(selected.as_ref().unwrap().token.clone());
            &selected.as_ref().unwrap().token
        } else {
            &value.value
        };
        let source = self
            .runtime
            .grants()
            .resolve(token)
            .map_err(|e| e.to_string())?;
        if source.starts_with(self.root.path()) {
            self.grants.push(token.clone());
            return Ok(if value.kind == ValueKind::File {
                selected.as_ref().unwrap().as_tool_value()
            } else {
                value
            });
        }
        let destination = self.root.path().join(format!(
            "{}-{}",
            uuid::Uuid::new_v4(),
            source.file_name().unwrap_or_default().to_string_lossy()
        ));
        copy_file(
            self.runtime
                .grants()
                .open_scoped(token)
                .map_err(|e| e.to_string())?,
            &destination,
            cancel,
        )?;
        let selected = self
            .runtime
            .grants()
            .grant(&destination)
            .map_err(|e| e.to_string())?;
        self.grants.push(selected.token.clone());
        if owned && source.starts_with(self.runtime.artifact_staging_root()) {
            let _ = std::fs::remove_file(source);
            self.runtime.grants().revoke(token);
        }
        Ok(selected.as_tool_value())
    }
    fn receive(
        &mut self,
        content: arcade_link::Content,
        cancel: &AtomicBool,
    ) -> Result<Vec<ToolValue>, String> {
        let mut values = Vec::new();
        match arcade_link::content::family(&content.kind) {
            "file" => {
                for path in content.all_paths() {
                    values.push(self.keep(
                        ToolValue {
                            kind: arcade_contract::ValueKind::File,
                            value: path.to_owned(),
                            mime: content.kind.clone(),
                        },
                        cancel,
                        false,
                    )?);
                }
            }
            "text" => values.push(ToolValue::text(
                arcade_link::handoff::read_text(&content).map_err(|e| e.to_string())?,
                &content.kind,
            )),
            "structured" | "screen" => values.push(ToolValue::text(
                content
                    .data
                    .ok_or("peer returned no structured data")?
                    .to_string(),
                &content.kind,
            )),
            _ => return Err("peer returned unsupported content".into()),
        }
        Ok(values)
    }
}
impl Drop for Workspace<'_> {
    fn drop(&mut self) {
        for token in &self.grants {
            self.runtime.grants().revoke(token);
        }
        self.runtime
            .grants()
            .revoke_output_directory(&self.directory);
    }
}
fn copy_file(
    mut input: std::fs::File,
    path: &std::path::Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(path).map_err(|e| e.to_string())?;
    let mut buffer = [0; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("pipeline cancelled".into());
        }
        let count = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            return Ok(());
        }
        output
            .write_all(&buffer[..count])
            .map_err(|e| e.to_string())?;
    }
}
fn connection_compatible(output: &str, input: &str, link: bool) -> bool {
    if link {
        arcade_link::content::type_matches(
            &crate::link::link_type_of_output(input),
            &crate::link::link_type_of_output(output),
        )
    } else {
        compatible(output, input)
    }
}

fn visit<'a>(
    node: &'a PipelineNode,
    nodes: &HashMap<&str, &'a PipelineNode>,
    visiting: &mut HashSet<&'a str>,
    visited: &mut HashSet<&'a str>,
    ordered: &mut Vec<&'a PipelineNode>,
) -> Result<(), PipelineError> {
    if visited.contains(node.id.as_str()) {
        return Ok(());
    }
    if !visiting.insert(node.id.as_str()) {
        return Err(PipelineError::Cycle);
    }
    for input in &node.inputs {
        if let InputSource::Node { node_id, .. } = input {
            let dependency = nodes
                .get(node_id.as_str())
                .ok_or_else(|| PipelineError::UnknownStage(node_id.clone()))?;
            visit(dependency, nodes, visiting, visited, ordered)?;
        }
    }
    visiting.remove(node.id.as_str());
    visited.insert(node.id.as_str());
    ordered.push(node);
    Ok(())
}

fn compatible(output_type: &str, input_type: &str) -> bool {
    output_type == input_type || input_type.strip_suffix("[]") == Some(output_type)
}

pub(crate) fn validate_pipeline_id(id: &str) -> Result<(), CoreError> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || id.starts_with('-')
        || id.ends_with('-')
        || id.contains("--")
    {
        return Err(CoreError::Execution(
            "pipeline ID must use lowercase letters, numbers, and single hyphens".into(),
        ));
    }
    Ok(())
}

pub(crate) fn humanize_id(id: &str) -> String {
    id.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn pipeline_manifest(
    runtime: &Arcade,
    pipeline: &Pipeline,
    tools: &[ToolManifest],
) -> ToolManifest {
    let mut input_types = BTreeSet::new();
    let mut output_types = BTreeSet::new();
    let mut related_tools = BTreeSet::new();
    let mut privacy_class = PrivacyClass::Local;
    let mut implemented = true;
    let by_node = pipeline
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect::<HashMap<_, _>>();
    let link_settings = crate::link::LinkSettings::load(runtime);
    for node in &pipeline.nodes {
        if let Some(link) = &node.link {
            let action = runtime.link_registry.get().and_then(|registry| {
                registry.with(|r| {
                    r.get(&link.app)
                        .filter(|m| m.settings.link_enabled && link_settings.uses(&link.app))
                        .and_then(|m| m.action(&link.action))
                        .cloned()
                })
            });
            if let Some(action) = action {
                implemented &=
                    action.available && action.on_this_platform() && action.version == link.version;
                for input in &node.inputs {
                    if matches!(input, InputSource::External { .. }) {
                        input_types.extend(action.accepts.iter().cloned());
                    }
                }
                if pipeline.output_nodes.contains(&node.id) {
                    output_types.extend(action.produces.iter().cloned());
                }
                if action.privacy == "cloud" {
                    privacy_class = PrivacyClass::Cloud;
                } else if action.privacy == "network" && privacy_class == PrivacyClass::Local {
                    privacy_class = PrivacyClass::Network;
                }
            } else {
                implemented = false;
            }
            continue;
        }
        related_tools.insert(node.tool_id.clone());
        let Some(tool) = tools.iter().find(|tool| tool.id == node.tool_id) else {
            implemented = false;
            continue;
        };
        implemented &= tool.status == ImplementationStatus::Implemented;
        if tool.privacy_class == PrivacyClass::Cloud {
            privacy_class = PrivacyClass::Cloud;
        } else if tool.privacy_class == PrivacyClass::Network
            && privacy_class == PrivacyClass::Local
        {
            privacy_class = PrivacyClass::Network;
        }
        for input in &node.inputs {
            if matches!(input, InputSource::External { .. }) {
                input_types.extend(
                    tool.inputs
                        .iter()
                        .map(|value| value.strip_suffix("[]").unwrap_or(value).to_owned()),
                );
            }
        }
    }
    for output_node in &pipeline.output_nodes {
        let Some(node) = by_node.get(output_node.as_str()) else {
            continue;
        };
        if let Some(tool) = tools.iter().find(|tool| tool.id == node.tool_id) {
            output_types.extend(tool.outputs.iter().cloned());
        }
    }
    if output_types.is_empty() {
        output_types.insert("text/plain".into());
    }
    let name = if pipeline.name.trim().is_empty() {
        humanize_id(&pipeline.id)
    } else {
        pipeline.name.clone()
    };
    let mut phrases = vec![name.clone(), "saved pipeline".into()];
    phrases.extend(pipeline.id.split('-').map(str::to_owned));
    let inputs: Vec<String> = input_types.into_iter().collect();
    let input_kind = if inputs.is_empty() {
        "none"
    } else if inputs.iter().any(|t| t == "folder/reference") {
        "folder"
    } else if inputs.iter().any(|t| t.starts_with("file/")) {
        "file"
    } else if inputs.iter().any(|t| t.ends_with("/url")) {
        "url"
    } else {
        "text"
    };
    let ui = serde_json::from_value(serde_json::json!({"version":1,"input":{"kind":input_kind,"label":"Pipeline input"},"controls":[]})).ok();
    ToolManifest {
        id: format!("arcade.pipeline.{}", pipeline.id),
        version: format!("{}.0.0", pipeline.version),
        api_version: arcade_contract::TOOL_API_VERSION.into(),
        name: name.clone(),
        description: format!("Run the saved {name} pipeline."),
        category: "Pipelines".into(),
        aliases: vec![pipeline.id.clone()],
        privacy_class,
        inputs,
        outputs: output_types.into_iter().collect(),
        providers: Vec::new(),
        status: if implemented {
            ImplementationStatus::Implemented
        } else {
            ImplementationStatus::Partial
        },
        platforms: Default::default(),
        permissions: serde_json::json!({}),
        execution: serde_json::json!({
            "runtime": "pipeline",
            "pipelineId": pipeline.id,
        }),
        phrases,
        related_tools: related_tools.into_iter().collect(),
        ui,
        presets: Vec::new(),
        link: None,
    }
}

/// The logic blocks of a flow. They are reserved tool ids (no tool has them) with their settings in the node's
/// options, so a pipeline with them keeps the same format. Each passes its input on: `flow.if` to output 0 when its
/// test holds and to output 1 otherwise, `flow.wait` after `seconds`, `flow.merge` the first input that arrived,
/// `flow.save` after copying it into `folder` (text as a `.txt` file); it then passes on the saved copy.
pub const LOGIC_IF: &str = "flow.if";
pub const LOGIC_SAVE: &str = "flow.save";
/// Renames the file it gets where it is (`pattern`, such as `{date} {name}`), keeping its extension.
pub const LOGIC_RENAME: &str = "flow.rename";
/// Moves the file it gets into `folder`: the file is no longer where it was.
pub const LOGIC_MOVE: &str = "flow.move";
/// Adds a line (`line`, such as `{date} {time}\t{text}`) to the end of a text or CSV `file`.
pub const LOGIC_APPEND: &str = "flow.append";
/// Shows a notification (`title`, `message`) through the host.
pub const LOGIC_NOTIFY: &str = "flow.notify";
/// Opens the file or link it gets in its usual app, through the host.
pub const LOGIC_OPEN: &str = "flow.open";

/// What a flow asks the host to do (see [`crate::Arcade::set_flow_actions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowAction {
    Notify { title: String, message: String },
    Open { target: String },
}
pub const LOGIC_WAIT: &str = "flow.wait";
pub const LOGIC_MERGE: &str = "flow.merge";
/// A Wait block waits at most a day.
pub const MAX_WAIT_SECONDS: u64 = 24 * 60 * 60;

pub fn is_logic(tool_id: &str) -> bool {
    matches!(
        tool_id,
        LOGIC_IF
            | LOGIC_WAIT
            | LOGIC_MERGE
            | LOGIC_SAVE
            | LOGIC_RENAME
            | LOGIC_MOVE
            | LOGIC_APPEND
            | LOGIC_NOTIFY
            | LOGIC_OPEN
    )
}

fn logic_info(tool_id: &str) -> StageInfo {
    StageInfo {
        inputs: vec![],
        outputs: vec!["*".into(); if tool_id == LOGIC_IF { 2 } else { 1 }],
        effects: vec![],
        interactive: false,
        required_inputs: 1,
    }
}

fn save_folder(node: &PipelineNode) -> Result<PathBuf, PipelineError> {
    node.options
        .get("folder")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .ok_or_else(|| PipelineError::StageFailed(node.id.clone(), "choose a folder".into()))
}

fn append_file(node: &PipelineNode) -> Result<PathBuf, PipelineError> {
    node.options
        .get("file")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|file| file.is_absolute() && file.file_name().is_some())
        .ok_or_else(|| PipelineError::StageFailed(node.id.clone(), "choose a file".into()))
}

/// What a block's templates can say about the value it got.
struct Facts {
    /// The file name without its extension, or the first line of text.
    name: String,
    /// The extension without its dot ("" for text).
    ext: String,
    /// The text itself, or the file name.
    text: String,
    path: Option<PathBuf>,
}

impl Facts {
    fn of(runtime: &Arcade, value: &ToolValue) -> Self {
        use arcade_contract::ValueKind;
        if matches!(value.kind, ValueKind::File | ValueKind::Artifact) {
            let path = runtime.grants().resolve(&value.value).ok();
            let name_of = |f: fn(&Path) -> Option<&std::ffi::OsStr>| {
                path.as_deref()
                    .and_then(f)
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            let file = without_copy_prefix(&name_of(Path::file_name)).to_owned();
            let (stem, ext) = match file.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() => (stem.to_owned(), ext.to_owned()),
                _ => (file.clone(), String::new()),
            };
            Facts {
                name: stem,
                ext,
                text: file,
                path,
            }
        } else {
            Facts {
                name: value
                    .value
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(80)
                    .collect(),
                ext: String::new(),
                text: value.value.clone(),
                path: None,
            }
        }
    }

    /// `{name}`, `{ext}`, `{text}`, `{date}` (2026-12-01), `{time}` (21-05-09 in names, 21:05:09 elsewhere).
    fn fill(&self, template: &str, in_name: bool) -> String {
        let now = chrono::Local::now();
        template
            .replace("{name}", &self.name)
            .replace("{ext}", &self.ext)
            .replace("{text}", &self.text)
            .replace("{date}", &now.format("%Y-%m-%d").to_string())
            .replace(
                "{time}",
                &now.format(if in_name { "%H-%M-%S" } else { "%H:%M:%S" })
                    .to_string(),
            )
    }
}

/// A file name from a pattern: no folders, no characters Windows refuses, and the extension kept.
fn file_name_from(pattern: &str, facts: &Facts) -> String {
    let filled = facts.fill(pattern, true);
    let mut name: String = filled
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    name = name.trim().trim_end_matches('.').to_owned();
    if name.is_empty() {
        name = if facts.name.is_empty() {
            "file".into()
        } else {
            facts.name.clone()
        };
    }
    let name: String = name.chars().take(200).collect();
    if facts.ext.is_empty()
        || name
            .to_lowercase()
            .ends_with(&format!(".{}", facts.ext.to_lowercase()))
    {
        name
    } else {
        format!("{name}.{}", facts.ext)
    }
}

/// The file a block acts on: for a copy of the flow's input, the user's file it came from.
fn file_input(
    runtime: &Arcade,
    node: &PipelineNode,
    value: &ToolValue,
    originals: &HashMap<PathBuf, PathBuf>,
) -> Result<(Facts, PathBuf), PipelineError> {
    let facts = Facts::of(runtime, value);
    let path = facts.path.clone().ok_or_else(|| {
        PipelineError::StageFailed(node.id.clone(), "this block takes a file".into())
    })?;
    Ok((facts, originals.get(&path).cloned().unwrap_or(path)))
}

fn file_path(runtime: &Arcade, value: &ToolValue) -> Option<PathBuf> {
    use arcade_contract::ValueKind;
    match value.kind {
        ValueKind::Artifact => runtime.grants().resolve(&value.value).ok(),
        ValueKind::File => std::fs::canonicalize(&value.value).ok(),
        _ => None,
    }
}

/// A pipeline's working copies are named `<uuid>-<name>`; blocks show and save the name alone.
fn without_copy_prefix(name: &str) -> &str {
    let bytes = name.as_bytes();
    let uuid = bytes.len() > 37
        && bytes[36] == b'-'
        && bytes[..36].iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    if uuid { &name[37..] } else { name }
}

fn granted(runtime: &Arcade, node: &PipelineNode, path: &Path) -> Result<ToolValue, PipelineError> {
    runtime
        .grants()
        .grant(path)
        .map(|file| file.as_tool_value())
        .map_err(|e| PipelineError::StageFailed(node.id.clone(), e.to_string()))
}

/// Puts a file a flow moved or renamed back where it was (the dashboard's Undo).
pub fn undo_activity(runtime: &Arcade, id: i64) -> Result<(), String> {
    let entry = runtime
        .storage()
        .activity_entry(id)
        .map_err(|e| e.to_string())?
        .ok_or("That change is no longer in the list")?;
    if entry.undone {
        return Err("That change was already undone".into());
    }
    let (from, to) = (Path::new(&entry.destination), Path::new(&entry.source));
    if !from.exists() {
        return Err(format!(
            "{} is no longer there, so there is nothing to put back",
            from.display()
        ));
    }
    if to.exists() {
        return Err(format!(
            "Another file is now at {}. Move or rename it first, then undo again.",
            to.display()
        ));
    }
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|e| format!("Couldn’t open {}: {e}", folder.display()))?;
    }
    move_file(from, to).map_err(|e| format!("Couldn’t put {} back: {e}", from.display()))?;
    runtime
        .storage()
        .mark_activity_undone(id)
        .map_err(|e| e.to_string())
}

/// Moves `from` to `to`, copying when they are on different drives.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

/// The Rename block: renames the file where it is and passes it on.
fn rename(
    runtime: &Arcade,
    node: &PipelineNode,
    value: &ToolValue,
    originals: &HashMap<PathBuf, PathBuf>,
) -> Result<ToolValue, PipelineError> {
    let (facts, path) = file_input(runtime, node, value, originals)?;
    let pattern = node
        .options
        .get("pattern")
        .and_then(Value::as_str)
        .unwrap_or("{name}");
    let name = file_name_from(pattern, &facts);
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    if path
        .file_name()
        .is_some_and(|current| current.to_string_lossy() == name)
    {
        return granted(runtime, node, &path);
    }
    let destination = free_name(&folder, &name);
    std::fs::rename(&path, &destination).map_err(|e| {
        PipelineError::StageFailed(
            node.id.clone(),
            format!("cannot rename {}: {e}", path.display()),
        )
    })?;
    let _ = runtime
        .storage()
        .record_activity("rename", &path, &destination);
    granted(runtime, node, &destination)
}

/// The Move block: moves the file into its folder (optionally renamed) and passes it on.
fn move_to(
    runtime: &Arcade,
    node: &PipelineNode,
    value: &ToolValue,
    originals: &HashMap<PathBuf, PathBuf>,
) -> Result<ToolValue, PipelineError> {
    let (facts, path) = file_input(runtime, node, value, originals)?;
    let folder = save_folder(node)?;
    std::fs::create_dir_all(&folder).map_err(|e| {
        PipelineError::StageFailed(
            node.id.clone(),
            format!("cannot open {}: {e}", folder.display()),
        )
    })?;
    let name = match node.options.get("pattern").and_then(Value::as_str) {
        Some(pattern) if !pattern.trim().is_empty() => file_name_from(pattern, &facts),
        _ => facts.text.clone(),
    };
    let replace = node.options.get("ifExists").and_then(Value::as_str) == Some("replace");
    let destination = if replace {
        folder.join(&name)
    } else {
        free_name(&folder, &name)
    };
    if destination == path {
        return granted(runtime, node, &path);
    }
    move_file(&path, &destination).map_err(|e| {
        PipelineError::StageFailed(
            node.id.clone(),
            format!("cannot move {}: {e}", path.display()),
        )
    })?;
    let _ = runtime
        .storage()
        .record_activity("move", &path, &destination);
    granted(runtime, node, &destination)
}

/// The Add to a file block: one line at the end of its file (made if missing).
fn append(runtime: &Arcade, node: &PipelineNode, value: &ToolValue) -> Result<(), PipelineError> {
    use std::io::Write;
    let file = append_file(node)?;
    let template = node
        .options
        .get("line")
        .and_then(Value::as_str)
        .unwrap_or("{date} {time}\t{text}");
    let facts = Facts::of(runtime, value);
    // One line per run: line breaks in the text become spaces.
    let line = facts.fill(template, false).replace(['\r', '\n'], " ");
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut handle = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut handle| {
            // Start on a new line if the file doesn't end with one.
            let len = handle.metadata()?.len();
            if len > 0 {
                use std::io::{Read, Seek, SeekFrom};
                let mut reader = std::fs::File::open(&file)?;
                reader.seek(SeekFrom::Start(len - 1))?;
                let mut last = [0u8; 1];
                reader.read_exact(&mut last)?;
                if last[0] != b'\n' {
                    handle.write_all(b"\n")?;
                }
            }
            Ok(handle)
        })
        .map_err(|e| {
            PipelineError::StageFailed(
                node.id.clone(),
                format!("cannot write {}: {e}", file.display()),
            )
        })?;
    writeln!(handle, "{line}").map_err(|e| {
        PipelineError::StageFailed(
            node.id.clone(),
            format!("cannot write {}: {e}", file.display()),
        )
    })
}

/// The Notify and Open blocks, done by the host.
fn act(runtime: &Arcade, node: &PipelineNode, value: &ToolValue) -> Result<(), PipelineError> {
    let Some(host) = runtime.flow_actions.get() else {
        return Ok(());
    };
    let facts = Facts::of(runtime, value);
    let action = if node.tool_id == LOGIC_NOTIFY {
        let option = |key: &str, fallback: &str| {
            facts.fill(
                node.options
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or(fallback),
                false,
            )
        };
        let mut message = option("message", "{text}");
        if message.chars().count() > 300 {
            message = message.chars().take(299).collect::<String>() + "…";
        }
        FlowAction::Notify {
            title: option("title", "Arcade Box"),
            message,
        }
    } else {
        FlowAction::Open {
            target: facts
                .path
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| value.value.trim().to_owned()),
        }
    };
    host(action).map_err(|message| PipelineError::StageFailed(node.id.clone(), message))
}

/// `name.ext`, or `name (2).ext` and so on when that is taken.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    if !path.exists() {
        return path;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|n| folder.join(format!("{stem} ({n}){extension}")))
        .find(|candidate| !candidate.exists())
        .unwrap_or(path)
}

/// The Save block: copies a file (or writes text) into its folder and passes on the copy.
fn save(
    runtime: &Arcade,
    node: &PipelineNode,
    value: &ToolValue,
) -> Result<ToolValue, PipelineError> {
    use arcade_contract::ValueKind;
    let failed = |message: String| PipelineError::StageFailed(node.id.clone(), message);
    let folder = save_folder(node)?;
    std::fs::create_dir_all(&folder)
        .map_err(|e| failed(format!("cannot open {}: {e}", folder.display())))?;
    let replace = node.options.get("ifExists").and_then(Value::as_str) == Some("replace");
    let target = |name: &str| {
        if replace {
            folder.join(name)
        } else {
            free_name(&folder, name)
        }
    };
    let destination = if matches!(value.kind, ValueKind::File | ValueKind::Artifact) {
        let source = runtime
            .grants()
            .resolve(&value.value)
            .map_err(|e| failed(e.to_string()))?;
        let name = source
            .file_name()
            .map(|n| without_copy_prefix(&n.to_string_lossy()).to_owned())
            .unwrap_or_else(|| "result".into());
        let destination = target(&name);
        if destination != source {
            std::fs::copy(&source, &destination)
                .map_err(|e| failed(format!("cannot save {}: {e}", destination.display())))?;
        }
        destination
    } else {
        let destination = target("text.txt");
        std::fs::write(&destination, &value.value)
            .map_err(|e| failed(format!("cannot save {}: {e}", destination.display())))?;
        destination
    };
    runtime
        .grants()
        .grant(&destination)
        .map(|file| file.as_tool_value())
        .map_err(|e| failed(e.to_string()))
}

/// The type a block's output carries: a tool's declared output, or for a logic block the type of what feeds it
/// (`None` when that is the flow's own input, known only at run time).
fn resolved_output(
    node: &PipelineNode,
    index: usize,
    by_id: &HashMap<&str, &PipelineNode>,
    runtime: &Arcade,
) -> Result<Option<String>, PipelineError> {
    if node.link.is_none() && is_logic(&node.tool_id) {
        if index >= logic_info(&node.tool_id).outputs.len() {
            return Err(PipelineError::MissingOutput(node.id.clone()));
        }
        return match node.inputs.first() {
            Some(InputSource::Node {
                node_id,
                output_index,
            }) => {
                let source = by_id
                    .get(node_id.as_str())
                    .ok_or_else(|| PipelineError::UnknownStage(node_id.clone()))?;
                resolved_output(source, *output_index, by_id, runtime)
            }
            _ => Ok(None),
        };
    }
    node.describe(runtime)?
        .outputs
        .get(index)
        .cloned()
        .map(Some)
        .ok_or_else(|| PipelineError::MissingOutput(node.id.clone()))
}

/// What an If block looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestField {
    /// The file name, with its extension.
    Name,
    /// The extension, without the dot.
    Extension,
    /// The MIME type, such as `image/png`.
    Type,
    /// The file size, or the text length, in bytes.
    Size,
    /// The text itself (a file has none).
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestOp {
    Is,
    IsNot,
    Contains,
    StartsWith,
    EndsWith,
    Greater,
    Less,
}

/// An If block's test, such as `{"field": "size", "op": "greater", "value": "5 MB"}`. Text comparisons ignore case;
/// sizes take B, KB, MB or GB (1 KB = 1024 bytes).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Test {
    pub field: TestField,
    pub op: TestOp,
    #[serde(default)]
    pub value: String,
}

/// What a test is checked against.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Subject {
    pub name: String,
    pub extension: String,
    pub mime: String,
    pub size: u64,
    pub text: String,
}

impl Subject {
    fn of(runtime: &Arcade, value: &ToolValue) -> Self {
        use arcade_contract::ValueKind;
        let mut subject = Subject {
            mime: value.mime.clone(),
            ..Default::default()
        };
        if matches!(value.kind, ValueKind::File | ValueKind::Artifact) {
            if let Ok(path) = runtime.grants().resolve(&value.value) {
                subject.name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                subject.extension = path
                    .extension()
                    .map(|e| e.to_string_lossy().into_owned())
                    .unwrap_or_default();
                subject.size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            }
        } else {
            subject.size = value.value.len() as u64;
            subject.text = value.value.clone();
        }
        subject
    }
}

impl Test {
    fn of(node: &PipelineNode) -> Result<Self, PipelineError> {
        node.options
            .get("test")
            .cloned()
            .and_then(|test| serde_json::from_value::<Test>(test).ok())
            .ok_or_else(|| {
                PipelineError::StageFailed(node.id.clone(), "the If block needs a test".into())
            })
    }

    pub fn holds(&self, subject: &Subject) -> bool {
        if self.field == TestField::Size {
            let Some(limit) = parse_size(&self.value) else {
                return false;
            };
            return match self.op {
                TestOp::Is => subject.size == limit,
                TestOp::IsNot => subject.size != limit,
                TestOp::Greater => subject.size > limit,
                TestOp::Less => subject.size < limit,
                _ => false,
            };
        }
        let have = match self.field {
            TestField::Name => &subject.name,
            TestField::Extension => &subject.extension,
            TestField::Type => &subject.mime,
            TestField::Text => &subject.text,
            TestField::Size => unreachable!(),
        }
        .to_lowercase();
        let want = self.value.trim().trim_start_matches('.').to_lowercase();
        let want = if self.field == TestField::Extension {
            want
        } else {
            self.value.to_lowercase()
        };
        match self.op {
            TestOp::Is => have == want,
            TestOp::IsNot => have != want,
            TestOp::Contains => have.contains(&want),
            TestOp::StartsWith => have.starts_with(&want),
            TestOp::EndsWith => have.ends_with(&want),
            TestOp::Greater | TestOp::Less => {
                match (have.trim().parse::<f64>(), want.trim().parse::<f64>()) {
                    (Ok(a), Ok(b)) if self.op == TestOp::Greater => a > b,
                    (Ok(a), Ok(b)) => a < b,
                    _ => false,
                }
            }
        }
    }
}

/// "5 MB", "500kb", "1.5 GB" or "2048" (bytes).
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim().to_lowercase();
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().ok()?;
    let factor = match unit.trim() {
        "" | "b" | "bytes" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    (number >= 0.0).then_some((number * factor) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn linked_runtime() -> (tempfile::TempDir, arcade_link::Locations, Arcade) {
        let dir = tempfile::tempdir().unwrap();
        let locations = arcade_link::Locations::under(dir.path());
        let runtime = Arcade::in_memory().unwrap();
        let mut manifest = arcade_link::Manifest::new(
            arcade_link::ids::LENS,
            "1",
            std::env::current_exe().unwrap().to_str().unwrap(),
        );
        manifest.actions.push(
            arcade_link::Action::new("lens.capture", "Capture", "capture")
                .produces(&["file/image", "screen/region"])
                .effects(&["opens-ui"])
                .interactive(true),
        );
        arcade_link::manifest::write_manifest(&locations, &manifest).unwrap();
        runtime
            .link_registry
            .set(arcade_link::SharedRegistry::load(&locations))
            .ok()
            .unwrap();
        (dir, locations, runtime)
    }
    fn capture_pipeline() -> Pipeline {
        serde_json::from_value(serde_json::json!({"id":"capture","name":"Capture","version":1,"nodes":[
            {"id":"capture","link":{"app":"arcade.lens","action":"lens.capture","version":1},"inputs":[]},
            {"id":"resize","toolId":"arcade.image.resize","inputs":[{"kind":"node","nodeId":"capture","outputIndex":0}],"options":{"mode":"percentage","percentage":50}}
        ],"outputNodes":["resize"]})).unwrap()
    }
    #[test]
    fn link_nodes_check_types_availability_versions_and_interactive_position() {
        let (_dir, locations, runtime) = linked_runtime();
        let mut pipeline = capture_pipeline();
        assert!(pipeline.validate(&runtime).is_ok());
        pipeline.nodes[1].tool_id = "arcade.text.clean".into();
        assert!(matches!(
            pipeline.validate(&runtime),
            Err(PipelineError::TypeMismatch { .. })
        ));
        pipeline.nodes[1] = pipeline.nodes[0].clone();
        pipeline.nodes[1].id = "second-picker".into();
        pipeline.output_nodes = vec!["second-picker".into()];
        assert!(matches!(
            pipeline.validate(&runtime),
            Err(PipelineError::InteractivePosition(_))
        ));
        pipeline = capture_pipeline();
        pipeline.nodes[0].link.as_mut().unwrap().version = 2;
        assert!(
            pipeline
                .validate(&runtime)
                .unwrap_err()
                .to_string()
                .contains("Needs repair")
        );
        pipeline.nodes[0].link.as_mut().unwrap().version = 1;
        crate::link::LinkSettings {
            enabled: true,
            disabled_peers: vec![arcade_link::ids::LENS.into()],
        }
        .save(&runtime)
        .unwrap();
        assert!(pipeline.validate(&runtime).is_err());
        crate::link::LinkSettings::default().save(&runtime).unwrap();
        let mut manifest = crate::link::consumer::registry(&runtime)
            .snapshot()
            .get(arcade_link::ids::LENS)
            .unwrap()
            .clone();
        manifest.actions[0].available = false;
        arcade_link::manifest::write_manifest(&locations, &manifest).unwrap();
        crate::link::consumer::registry(&runtime).refresh();
        assert!(pipeline.validate(&runtime).is_err());
        std::fs::remove_file(locations.registry.join("arcade.lens.json")).unwrap();
        crate::link::consumer::registry(&runtime).refresh();
        assert!(pipeline.validate(&runtime).is_err());
    }
    #[test]
    fn effect_approval_is_required_and_bound_to_definition_and_effects() {
        let (_dir, locations, runtime) = linked_runtime();
        let mut manifest = crate::link::consumer::registry(&runtime)
            .snapshot()
            .get(arcade_link::ids::LENS)
            .unwrap()
            .clone();
        manifest.actions[0].effects.push("sends-to-device".into());
        arcade_link::manifest::write_manifest(&locations, &manifest).unwrap();
        crate::link::consumer::registry(&runtime).refresh();
        let mut pipeline = capture_pipeline();
        assert!(matches!(
            pipeline.confirm_effects(&runtime),
            Err(PipelineError::NeedsConfirmation(_))
        ));
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = count.clone();
        runtime.set_pipeline_confirmation(move |_, effects| {
            assert!(effects.iter().any(|e| e == "sends-to-device"));
            observed.fetch_add(1, Ordering::Relaxed);
            true
        });
        pipeline.confirm_effects(&runtime).unwrap();
        pipeline.confirm_effects(&runtime).unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 1);
        pipeline.version += 1;
        pipeline.confirm_effects(&runtime).unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 2);
        manifest.actions[0].effects.push("network".into());
        arcade_link::manifest::write_manifest(&locations, &manifest).unwrap();
        crate::link::consumer::registry(&runtime).refresh();
        pipeline.confirm_effects(&runtime).unwrap();
        assert_eq!(count.load(Ordering::Relaxed), 3);
    }
    #[test]
    fn pipeline_files_stay_private_and_only_final_files_survive() {
        let runtime = Arcade::in_memory().unwrap();
        let source_dir = tempfile::tempdir().unwrap();
        let source = source_dir.path().join("source.png");
        image::RgbImage::new(24, 16).save(&source).unwrap();
        let before = std::fs::read(&source).unwrap();
        let selected = runtime.grants().grant(&source).unwrap();
        let pipeline: Pipeline = serde_json::from_value(serde_json::json!({"id":"files","name":"Files","version":1,"nodes":[
            {"id":"resize","toolId":"arcade.image.resize","inputs":[{"kind":"external","index":0}],"options":{"mode":"percentage","percentage":50}},
            {"id":"convert","toolId":"arcade.image.convert","inputs":[{"kind":"node","nodeId":"resize","outputIndex":0}],"options":{"format":"webp"}}
        ],"outputNodes":["convert"]})).unwrap();
        // Skips without a usable libvips (8.14+), like the image tests: Ubuntu 22.04's 8.12 is found but not
        // compatible, and the run then fails with "libvips isn't installed" (D24).
        if !crate::provider::discover_vips(None)
            .iter()
            .any(|provider| provider.compatible)
        {
            return;
        }
        let result = pipeline
            .run(
                &runtime,
                vec![selected.as_tool_value()],
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(result.len(), 1);
        let output = runtime
            .grants()
            .resolve(&result["convert"][0].value)
            .unwrap();
        assert!(output.is_file());
        assert_eq!(image::image_dimensions(output).unwrap(), (12, 8));
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read_dir(source_dir.path()).unwrap().count(), 1);
        assert!(
            !std::fs::read_dir(runtime.artifact_staging_root())
                .unwrap()
                .any(|e| e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("pipeline-job-"))
        );
        let mut broken = pipeline.clone();
        broken.nodes[1].options = serde_json::json!({"format":"bad-format"});
        assert!(
            broken
                .run(
                    &runtime,
                    vec![selected.as_tool_value()],
                    &AtomicBool::new(false)
                )
                .is_err()
        );
        assert!(
            !std::fs::read_dir(runtime.artifact_staging_root())
                .unwrap()
                .any(|e| e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("pipeline-job-"))
        );
    }
    #[test]
    fn rejects_cycles_and_bad_types() {
        let runtime = Arcade::in_memory().unwrap();
        let mut pipeline = Pipeline {
            id: "test".into(),
            name: "Test Pipeline".into(),
            version: 1,
            nodes: vec![
                PipelineNode {
                    id: "a".into(),
                    link: None,
                    tool_id: "arcade.text.case".into(),
                    inputs: vec![InputSource::Node {
                        node_id: "b".into(),
                        output_index: 0,
                    }],
                    options: Value::Null,
                },
                PipelineNode {
                    id: "b".into(),
                    link: None,
                    tool_id: "arcade.text.clean".into(),
                    inputs: vec![InputSource::Node {
                        node_id: "a".into(),
                        output_index: 0,
                    }],
                    options: Value::Null,
                },
            ],
            output_nodes: vec!["b".into()],
        };
        assert!(matches!(
            pipeline.validate(&runtime),
            Err(PipelineError::Cycle)
        ));
        pipeline.nodes[0].inputs = vec![InputSource::External { index: 0 }];
        assert_eq!(pipeline.validate(&runtime).unwrap().len(), 2);
    }

    #[test]
    fn executes_typed_chain() {
        let runtime = Arcade::in_memory().unwrap();
        let pipeline = Pipeline {
            id: "clean".into(),
            name: "Clean Text".into(),
            version: 1,
            nodes: vec![
                PipelineNode {
                    id: "upper".into(),
                    link: None,
                    tool_id: "arcade.text.case".into(),
                    inputs: vec![InputSource::External { index: 0 }],
                    options: serde_json::json!({"mode":"upper"}),
                },
                PipelineNode {
                    id: "trim".into(),
                    link: None,
                    tool_id: "arcade.text.clean".into(),
                    inputs: vec![InputSource::Node {
                        node_id: "upper".into(),
                        output_index: 0,
                    }],
                    options: serde_json::json!({"trim":true}),
                },
            ],
            output_nodes: vec!["trim".into()],
        };
        let results = pipeline
            .run(
                &runtime,
                vec![ToolValue::text(" hello ", "text/plain")],
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(results["trim"][0].value, "HELLO");
    }

    #[test]
    fn shared_values_reach_every_consumer_and_final_outputs() {
        // `upper` feeds two stages and is itself a final output; the
        // external input feeds two stages. Moving a value to its last
        // consumer must not starve the others.
        let runtime = Arcade::in_memory().unwrap();
        let node = |id: &str, tool: &str, inputs: Vec<InputSource>, options| PipelineNode {
            id: id.into(),
            link: None,
            tool_id: tool.into(),
            inputs,
            options,
        };
        let from = |id: &str| InputSource::Node {
            node_id: id.into(),
            output_index: 0,
        };
        let pipeline = Pipeline {
            id: "branch".into(),
            name: "Branch".into(),
            version: 1,
            nodes: vec![
                node(
                    "upper",
                    "arcade.text.case",
                    vec![InputSource::External { index: 0 }],
                    serde_json::json!({"mode":"upper"}),
                ),
                node(
                    "lower",
                    "arcade.text.case",
                    vec![InputSource::External { index: 0 }],
                    serde_json::json!({"mode":"lower"}),
                ),
                node(
                    "trim",
                    "arcade.text.clean",
                    vec![from("upper")],
                    serde_json::json!({"trim":true}),
                ),
                node(
                    "again",
                    "arcade.text.case",
                    vec![from("upper")],
                    serde_json::json!({"mode":"lower"}),
                ),
            ],
            output_nodes: vec![
                "upper".into(),
                "lower".into(),
                "trim".into(),
                "again".into(),
            ],
        };
        let results = pipeline
            .run(
                &runtime,
                vec![ToolValue::text(" Hello ", "text/plain")],
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(results["upper"][0].value, " HELLO ");
        assert_eq!(results["lower"][0].value, " hello ");
        assert_eq!(results["trim"][0].value, "HELLO");
        assert_eq!(results["again"][0].value, " hello ");
    }

    #[test]
    fn validation_rejects_stages_without_required_inputs() {
        let runtime = Arcade::in_memory().unwrap();
        let pipeline = Pipeline {
            id: "missing-input".into(),
            name: "Missing Input".into(),
            version: 1,
            nodes: vec![PipelineNode {
                id: "case".into(),
                link: None,
                tool_id: "arcade.text.case".into(),
                inputs: vec![],
                options: Value::Null,
            }],
            output_nodes: vec!["case".into()],
        };

        assert!(matches!(
            pipeline.validate(&runtime),
            Err(PipelineError::MissingInputs(stage)) if stage == "case"
        ));
    }

    #[test]
    fn validation_allows_stages_with_optional_inputs_to_receive_none() {
        let runtime = Arcade::in_memory().unwrap();
        let pipeline = Pipeline {
            id: "optional-input".into(),
            name: "Optional Input".into(),
            version: 1,
            nodes: vec![PipelineNode {
                id: "processes".into(),
                link: None,
                tool_id: "arcade.system.process".into(),
                inputs: vec![],
                options: Value::Null,
            }],
            output_nodes: vec!["processes".into()],
        };

        assert!(pipeline.validate(&runtime).is_ok());
    }

    #[test]
    fn validation_enforces_multi_input_minimums() {
        let runtime = Arcade::in_memory().unwrap();
        let pipeline = Pipeline {
            id: "two-inputs".into(),
            name: "Two Inputs".into(),
            version: 1,
            nodes: vec![PipelineNode {
                id: "merge".into(),
                link: None,
                tool_id: "arcade.pdf.merge".into(),
                inputs: vec![InputSource::External { index: 0 }],
                options: Value::Null,
            }],
            output_nodes: vec!["merge".into()],
        };

        assert!(matches!(
            pipeline.validate(&runtime),
            Err(PipelineError::TooFewInputs {
                stage,
                required: 2,
            }) if stage == "merge"
        ));
    }

    #[test]
    fn validation_rejects_pipelines_without_outputs() {
        let runtime = Arcade::in_memory().unwrap();
        let pipeline = Pipeline {
            id: "no-output".into(),
            name: "No Output".into(),
            version: 1,
            nodes: vec![PipelineNode {
                id: "case".into(),
                link: None,
                tool_id: "arcade.text.case".into(),
                inputs: vec![InputSource::External { index: 0 }],
                options: Value::Null,
            }],
            output_nodes: vec![],
        };

        assert!(matches!(
            pipeline.validate(&runtime),
            Err(PipelineError::NoOutputs)
        ));
    }

    #[test]
    fn validation_allows_inputless_generator_stages() {
        let runtime = Arcade::in_memory().unwrap();
        let pipeline = Pipeline {
            id: "system-info".into(),
            name: "System Info".into(),
            version: 1,
            nodes: vec![PipelineNode {
                id: "info".into(),
                link: None,
                tool_id: "arcade.system.system-info".into(),
                inputs: vec![],
                options: Value::Null,
            }],
            output_nodes: vec!["info".into()],
        };

        assert!(pipeline.validate(&runtime).is_ok());
    }

    #[test]
    fn if_tests_names_extensions_types_sizes_and_text() {
        let file = Subject {
            name: "Report Q3.PDF".into(),
            extension: "PDF".into(),
            mime: "application/pdf".into(),
            size: 6 * 1024 * 1024,
            text: String::new(),
        };
        let test = |field, op, value: &str| Test {
            field,
            op,
            value: value.into(),
        };
        assert!(test(TestField::Extension, TestOp::Is, ".pdf").holds(&file));
        assert!(test(TestField::Name, TestOp::Contains, "q3").holds(&file));
        assert!(test(TestField::Type, TestOp::StartsWith, "application/").holds(&file));
        assert!(test(TestField::Size, TestOp::Greater, "5 MB").holds(&file));
        assert!(!test(TestField::Size, TestOp::Less, "5mb").holds(&file));
        assert!(!test(TestField::Size, TestOp::Greater, "five").holds(&file));
        assert_eq!(parse_size("1.5 KB"), Some(1536));
        assert_eq!(parse_size("2048"), Some(2048));
        assert_eq!(parse_size("3 parsecs"), None);
    }

    #[test]
    fn an_if_block_sends_its_input_one_way_and_skips_the_other_branch() {
        let runtime = Arcade::in_memory().unwrap();
        let node = |id: &str, tool: &str, inputs: Vec<InputSource>, options| PipelineNode {
            id: id.into(),
            link: None,
            tool_id: tool.into(),
            inputs,
            options,
        };
        let from = |id: &str, output_index| InputSource::Node {
            node_id: id.into(),
            output_index,
        };
        let pipeline = Pipeline {
            id: "flow".into(),
            name: "Flow".into(),
            version: 1,
            nodes: vec![
                node(
                    "check",
                    LOGIC_IF,
                    vec![InputSource::External { index: 0 }],
                    serde_json::json!({"test":{"field":"text","op":"contains","value":"urgent"}}),
                ),
                node(
                    "loud",
                    "arcade.text.case",
                    vec![from("check", 0)],
                    serde_json::json!({"mode":"upper"}),
                ),
                node(
                    "quiet",
                    "arcade.text.case",
                    vec![from("check", 1)],
                    serde_json::json!({"mode":"lower"}),
                ),
                node(
                    "either",
                    LOGIC_MERGE,
                    vec![from("loud", 0), from("quiet", 0)],
                    serde_json::json!({}),
                ),
                node(
                    "pause",
                    LOGIC_WAIT,
                    vec![from("either", 0)],
                    serde_json::json!({"seconds":0}),
                ),
            ],
            output_nodes: vec!["loud".into(), "quiet".into(), "pause".into()],
        };
        let run = |text: &str| {
            pipeline
                .run(
                    &runtime,
                    vec![ToolValue::text(text, "text/plain")],
                    &AtomicBool::new(false),
                )
                .unwrap()
        };
        let urgent = run("Urgent: call back");
        assert_eq!(urgent["loud"][0].value, "URGENT: CALL BACK");
        assert!(urgent["quiet"].is_empty());
        assert_eq!(urgent["pause"][0].value, "URGENT: CALL BACK");
        let calm = run("Lunch at One");
        assert!(calm["loud"].is_empty());
        assert_eq!(calm["quiet"][0].value, "lunch at one");
        assert_eq!(calm["pause"][0].value, "lunch at one");
        let mut broken = pipeline.clone();
        broken.nodes[0].options = serde_json::json!({});
        assert!(matches!(
            broken.validate(&runtime),
            Err(PipelineError::StageFailed(id, _)) if id == "check"
        ));
    }

    #[test]
    fn a_save_block_writes_into_its_folder_without_overwriting() {
        let runtime = Arcade::in_memory().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let pipeline = Pipeline {
            id: "keep".into(),
            name: "Keep".into(),
            version: 1,
            nodes: vec![PipelineNode {
                id: "save".into(),
                link: None,
                tool_id: LOGIC_SAVE.into(),
                inputs: vec![InputSource::External { index: 0 }],
                options: serde_json::json!({ "folder": folder.path() }),
            }],
            output_nodes: vec!["save".into()],
        };
        for _ in 0..2 {
            let out = pipeline
                .run(
                    &runtime,
                    vec![ToolValue::text("hello", "text/plain")],
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert!(runtime.grants().resolve(&out["save"][0].value).is_ok());
        }
        assert_eq!(
            std::fs::read_to_string(folder.path().join("text.txt")).unwrap(),
            "hello"
        );
        assert!(folder.path().join("text (2).txt").exists());
        let mut nowhere = pipeline.clone();
        nowhere.nodes[0].options = serde_json::json!({ "folder": "relative" });
        assert!(nowhere.validate(&runtime).is_err());
    }

    #[test]
    fn file_blocks_rename_move_log_and_notify() {
        let runtime = Arcade::in_memory().unwrap();
        let notes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = notes.clone();
        runtime.set_flow_actions(move |action| {
            seen.lock().unwrap().push(action);
            Ok(())
        });
        let inbox = tempfile::tempdir().unwrap();
        let sorted = tempfile::tempdir().unwrap();
        let log = inbox.path().join("logs").join("moved.csv");
        let file = inbox.path().join("Scan 3.pdf");
        std::fs::write(&file, b"%PDF-1.7").unwrap();
        let node = |id: &str, tool: &str, from: Option<&str>, options| PipelineNode {
            id: id.into(),
            link: None,
            tool_id: tool.into(),
            inputs: vec![match from {
                Some(node_id) => InputSource::Node {
                    node_id: node_id.into(),
                    output_index: 0,
                },
                None => InputSource::External { index: 0 },
            }],
            options,
        };
        let pipeline = Pipeline {
            id: "tidy".into(),
            name: "Tidy".into(),
            version: 1,
            nodes: vec![
                node(
                    "rename",
                    LOGIC_RENAME,
                    None,
                    serde_json::json!({ "pattern": "invoice {name}" }),
                ),
                node(
                    "move",
                    LOGIC_MOVE,
                    Some("rename"),
                    serde_json::json!({ "folder": sorted.path() }),
                ),
                node(
                    "log",
                    LOGIC_APPEND,
                    Some("move"),
                    serde_json::json!({ "file": log, "line": "{name},{ext}" }),
                ),
                node(
                    "tell",
                    LOGIC_NOTIFY,
                    Some("log"),
                    serde_json::json!({ "title": "Filed", "message": "{text}" }),
                ),
            ],
            output_nodes: vec!["tell".into()],
        };
        let start = runtime.grants().grant(&file).unwrap().as_tool_value();
        let out = pipeline
            .run(&runtime, vec![start], &AtomicBool::new(false))
            .unwrap();
        let moved = sorted.path().join("invoice Scan 3.pdf");
        assert!(
            moved.exists(),
            "{:?}",
            std::fs::read_dir(sorted.path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect::<Vec<_>>()
        );
        assert!(!file.exists());
        // Both changes are in Activity, newest first, and Undo walks them back to where the file started.
        let activity = runtime.storage().activity(10).unwrap();
        assert_eq!(
            activity
                .iter()
                .map(|entry| entry.kind.as_str())
                .collect::<Vec<_>>(),
            ["move", "rename"]
        );
        assert!(
            undo_activity(&runtime, activity[1].id).is_err(),
            "rename first would leave the moved file behind"
        );
        undo_activity(&runtime, activity[0].id).unwrap();
        undo_activity(&runtime, activity[1].id).unwrap();
        assert!(file.exists() && !moved.exists());
        assert!(undo_activity(&runtime, activity[0].id).is_err());
        std::fs::rename(&file, inbox.path().join("elsewhere.pdf")).unwrap();
        // The flow's result is published as a copy of the moved file.
        let published = runtime.grants().resolve(&out["tell"][0].value).unwrap();
        assert!(published.ends_with("invoice Scan 3.pdf"), "{published:?}");
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "invoice Scan 3,pdf\n"
        );
        assert_eq!(
            *notes.lock().unwrap(),
            vec![FlowAction::Notify {
                title: "Filed".into(),
                message: "invoice Scan 3.pdf".into()
            }]
        );
        let mut text = pipeline.clone();
        text.nodes.truncate(1);
        text.output_nodes = vec!["rename".into()];
        assert!(
            text.run(
                &runtime,
                vec![ToolValue::text("hi", "text/plain")],
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert_eq!(
            file_name_from(
                "a/b:{name}?",
                &Facts {
                    name: "x".into(),
                    ext: "png".into(),
                    text: String::new(),
                    path: None
                }
            ),
            "a-b-x-.png"
        );
    }
}
