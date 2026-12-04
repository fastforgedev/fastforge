use anyhow::{Result, anyhow};
use dialoguer::{Input, MultiSelect, theme::ColorfulTheme};
use fastforge_engine::builder::Platform;

use super::templates::{
    PlatformSelection, SUPPORTED_PUBLISHERS, SUPPORTED_STORES, available_targets_for_platform,
    default_targets_for_platform,
};

pub struct PromptDefaults {
    pub detected_platforms: Vec<Platform>,
    pub host_platform: Option<Platform>,
    pub preset_platforms: Vec<Platform>,
    pub preset_targets: Vec<String>,
    pub preset_publishers: Vec<String>,
    pub preset_stores: Vec<String>,
    pub workflow_name: String,
}

pub struct PromptResult {
    pub platforms: Vec<PlatformSelection>,
    pub publishers: Vec<String>,
    pub stores: Vec<String>,
    pub workflow_name: String,
}

/// Runs the interactive `dialoguer` wizard to collect init choices.
pub fn run_interactive(defaults: &PromptDefaults) -> Result<PromptResult> {
    let theme = ColorfulTheme::default();

    // 1. Platforms
    let selected_platforms = if !defaults.preset_platforms.is_empty() {
        defaults.preset_platforms.clone()
    } else {
        let all_platforms = Platform::all();
        let labels: Vec<&str> = all_platforms.iter().map(|p| p.as_str()).collect();
        let preselected: Vec<bool> = all_platforms
            .iter()
            .map(|p| {
                if !defaults.detected_platforms.is_empty() {
                    defaults.detected_platforms.contains(p)
                } else {
                    defaults.host_platform == Some(*p)
                }
            })
            .collect();

        let indices = MultiSelect::with_theme(&theme)
            .with_prompt("Select target platform(s) (Space to toggle, Enter to confirm)")
            .items(&labels)
            .defaults(&preselected)
            .interact()?;

        if indices.is_empty() {
            return Err(anyhow!("At least one platform must be selected."));
        }
        indices.into_iter().map(|i| all_platforms[i]).collect()
    };

    // 2. Targets per platform
    let mut platform_selections = Vec::new();
    for platform in selected_platforms {
        let available = available_targets_for_platform(platform);
        let matching_presets: Vec<String> = defaults
            .preset_targets
            .iter()
            .filter(|t| available.contains(&t.as_str()))
            .cloned()
            .collect();

        let targets = if !matching_presets.is_empty() {
            matching_presets
        } else if available.len() == 1 {
            vec![available[0].to_string()]
        } else {
            let recommended = default_targets_for_platform(platform);
            let preselected: Vec<bool> =
                available.iter().map(|t| recommended.contains(t)).collect();

            let indices = MultiSelect::with_theme(&theme)
                .with_prompt(format!(
                    "Select package target(s) for {} (Space to toggle, Enter to confirm)",
                    platform.as_str()
                ))
                .items(available)
                .defaults(&preselected)
                .interact()?;

            if indices.is_empty() {
                recommended.iter().map(|t| (*t).to_string()).collect()
            } else {
                indices
                    .into_iter()
                    .map(|i| available[i].to_string())
                    .collect()
            }
        };

        platform_selections.push(PlatformSelection { platform, targets });
    }

    // 3. Publishers (optional)
    let publishers = if !defaults.preset_publishers.is_empty() {
        defaults.preset_publishers.clone()
    } else {
        let indices = MultiSelect::with_theme(&theme)
            .with_prompt("Select optional publisher step(s) (Enter to skip)")
            .items(SUPPORTED_PUBLISHERS)
            .interact()?;
        indices
            .into_iter()
            .map(|i| SUPPORTED_PUBLISHERS[i].to_string())
            .collect()
    };

    // 4. Stores in .fastforge/config.yaml (optional)
    let stores = if !defaults.preset_stores.is_empty() {
        defaults.preset_stores.clone()
    } else {
        let indices = MultiSelect::with_theme(&theme)
            .with_prompt("Configure store catalog in .fastforge/config.yaml? (Enter to skip)")
            .items(SUPPORTED_STORES)
            .interact()?;
        indices
            .into_iter()
            .map(|i| SUPPORTED_STORES[i].to_string())
            .collect()
    };

    // 5. Workflow file name
    let workflow_name: String = Input::with_theme(&theme)
        .with_prompt("Workflow file name (under .fastforge/workflows/)")
        .default(defaults.workflow_name.clone())
        .interact_text()?;

    Ok(PromptResult {
        platforms: platform_selections,
        publishers,
        stores,
        workflow_name,
    })
}
