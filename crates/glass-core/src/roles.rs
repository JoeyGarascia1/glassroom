//! Which local model does what. The user points two roles at a model, "main" for work that needs
//! the best one and "bulk" for simple work on a lot of material. Replacing a model by a newer one
//! then takes one change here, and one to go back.
use crate::config::AppConfig;
use crate::provider::layout::missing_models_folder;
use crate::provider::{ModelInfo, ModelState, Reasoning};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleModel {
    pub model: String,
    /// How much agents' jobs think when they don't say so. Empty means `usual_level`
    #[serde(default)]
    pub reasoning: Option<Reasoning>,
    /// Optional per-role context length override (tokens). When unset, uses the profile default.
    #[serde(default)]
    pub context_length: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelRole {
    pub now: Option<RoleModel>,
    /// What the role had before its model was last changed
    pub before: Option<RoleModel>,
}

impl ModelRole {
    pub fn of(model: impl Into<String>) -> Self {
        let now = RoleModel {
            model: model.into(),
            reasoning: None,
            context_length: None,
        };
        Self { now: Some(now), before: None }
    }

    /// Keeps the model that `old` had, if this is another one.
    pub fn remember(&mut self, old: &ModelRole) {
        let model = |role: &ModelRole| role.now.as_ref().map(|m| m.model.clone());
        if old.now.is_some() && model(old) != model(self) {
            self.before = old.now.clone();
        }
    }

    pub fn sanitize(&mut self) {
        for slot in [&mut self.now, &mut self.before] {
            slot.take_if(|m| m.model.trim().is_empty());
        }
    }
}

/// The model a task gets.
#[derive(Debug)]
pub struct Picked {
    pub model: ModelInfo,
    /// For a job that doesn't say how much to think
    pub reasoning: Option<Reasoning>,
    /// Why it is another model than the one asked for
    pub note: Option<String>,
}

fn find<'a>(models: &'a [ModelInfo], id: &str) -> Option<&'a ModelInfo> {
    models.iter().find(|m| m.id == id)
}

fn is_loaded(m: &&ModelInfo) -> bool {
    m.state == ModelState::Loaded
}

/// Returns the configured per-role context length override for `model_id`, if any.
pub fn context_length_for(cfg: &AppConfig, model_id: &str) -> Option<u32> {
    [cfg.main_model.now.as_ref(), cfg.bulk_model.now.as_ref()]
        .into_iter()
        .flatten()
        .filter(|r| r.model == model_id)
        .filter_map(|r| r.context_length)
        .filter(|&c| c >= 1024)
        .max()
}

/// What is installed, so the calling agent can correct itself in one step.
fn installed(cfg: &AppConfig, models: &[ModelInfo]) -> String {
    if !models.is_empty() {
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        return format!("Installed models: {}", ids.join(", "));
    }
    match missing_models_folder().filter(|_| cfg.provider_mode == crate::config::ProviderMode::Live) {
        Some(folder) => format!(
            "No models are installed. LM Studio keeps them in {}, which isn't there. If that is on an external drive, ask the user whether it is connected.",
            folder.display()
        ),
        None => "No models are installed.".to_string(),
    }
}

/// `requested` is a role, an exact ID or an unambiguous part of a name. Without it the task gets
/// the model of its chat, then the main model, then whatever is loaded. A role or a chat whose
/// model is gone gets another one, and `Picked::note` says so.
pub fn pick(
    cfg: &AppConfig,
    models: &[ModelInfo],
    requested: Option<&str>,
    chat_model: Option<&str>,
) -> Result<Picked> {
    let requested = requested.map(str::trim).filter(|s| !s.is_empty());
    let is_role = |name: &str| requested.is_some_and(|r| r.eq_ignore_ascii_case(name));
    let mut gone: Vec<String> = Vec::new();
    let done = |model: &ModelInfo, role: Option<&RoleModel>, gone: Vec<String>| {
        let same = |r: &&RoleModel| r.model == model.id;
        // The level belongs to the model, whichever way a task gets to it
        let level = [role, cfg.main_model.now.as_ref(), cfg.bulk_model.now.as_ref()]
            .into_iter()
            .flatten()
            .find(same)
            .and_then(|r| r.reasoning);
        let note = (!gone.is_empty())
            .then(|| format!("{} So this ran on {}.", gone.join(" "), model.id));
        let is = |role: &ModelRole| role.now.as_ref().is_some_and(|r| r.model == model.id);
        // One model may have both roles. Then it depends on what was asked for
        let bulk = is_role("bulk") || (is(&cfg.bulk_model) && !is(&cfg.main_model));
        Picked { model: model.clone(), reasoning: level.or_else(|| usual_level(model, bulk)), note }
    };

    if let Some(name) = requested {
        let wanted = name.to_lowercase();
        let exact = |m: &&ModelInfo| {
            m.id.to_lowercase() == wanted || m.display_name.to_lowercase() == wanted
        };
        if let Some(m) = models.iter().find(exact) {
            return Ok(done(m, None, gone));
        }
        if !is_role("main") && !is_role("bulk") {
            let part = |m: &&ModelInfo| {
                m.id.to_lowercase().contains(&wanted)
                    || m.display_name.to_lowercase().contains(&wanted)
            };
            let partial: Vec<&ModelInfo> = models.iter().filter(part).collect();
            return match partial.as_slice() {
                [only] => Ok(done(only, None, gone)),
                [] => Err(anyhow!("Model `{name}` is not installed. {}", installed(cfg, models))),
                _ => Err(anyhow!("`{name}` matches several models. {}", installed(cfg, models))),
            };
        }
    } else if let Some(id) = chat_model {
        match find(models, id) {
            Some(m) => return Ok(done(m, None, gone)),
            None => gone.push(format!("This chat's model {id} isn't installed any more.")),
        }
    }

    if is_role("bulk") {
        match &cfg.bulk_model.now {
            Some(role) => match find(models, &role.model) {
                Some(m) => return Ok(done(m, Some(role), gone)),
                None => gone.push(format!(
                    "The user's bulk model {} isn't installed any more; tell them.",
                    role.model
                )),
            },
            None => gone.push("The user has set no bulk model.".to_string()),
        }
    }
    if let Some(role) = &cfg.main_model.now {
        match find(models, &role.model) {
            Some(m) => return Ok(done(m, Some(role), gone)),
            None => gone.push(format!(
                "The user's main model {} isn't installed any more; tell them.",
                role.model
            )),
        }
    }
    if let Some(m) = models.iter().find(is_loaded) {
        return Ok(done(m, None, gone));
    }
    if let [only] = models {
        return Ok(done(only, None, gone));
    }
    gone.push(match cfg.main_model.now {
        Some(_) => "No model is loaded, so pass `model`.".to_string(),
        None => "No model is loaded and the user has set no main model, so pass `model`.".to_string(),
    });
    bail!("{} {}", gone.join(" "), installed(cfg, models))
}

/// How much an agent's job thinks when neither it nor the user says so. Bulk work gets a little: a
/// model such as Qwen4 thinks hard by default, which is long for simple work. Some models, such as
/// Muse Glimmer, can't stop thinking and use their highest level by default. For the main model
/// that becomes "medium": in Meta's own tests most of what more thinking gains comes with it.
fn usual_level(model: &ModelInfo, bulk: bool) -> Option<Reasoning> {
    let can_stop = model.offers(Reasoning::Off);
    let has = |level| model.offers(level).then_some(level);
    match (bulk, can_stop) {
        // Only a switch, so there is no "a little"
        (true, true) => has(Reasoning::Low).or(Some(Reasoning::Off)),
        (true, false) => has(Reasoning::Low),
        (false, true) => None,
        (false, false) => has(Reasoning::Low).and(has(Reasoning::Medium).or(Some(Reasoning::Low))),
    }
}

/// For a spoken question: one that can answer at once if there is one, the main model first.
pub fn pick_for_voice<'a>(cfg: &AppConfig, models: &'a [ModelInfo]) -> Option<&'a ModelInfo> {
    let main = cfg.main_model.now.as_ref().and_then(|r| find(models, &r.model));
    main.filter(is_loaded)
        .or_else(|| models.iter().find(is_loaded))
        .or(main)
}
