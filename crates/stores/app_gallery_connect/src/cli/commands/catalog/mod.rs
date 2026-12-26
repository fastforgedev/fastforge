pub mod pull;
pub mod push;

use crate::cli::GlobalArgs;
use crate::types::{AppInfo, AppInfoUpdate, LanguageInfo, LanguageInfoUpdate};
use anyhow::Result;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};

pub use pull::PullArgs;
pub use push::PushArgs;

pub const DEFAULT_CATALOG_ROOT: &str = ".fastforge/stores/appgallery";

#[derive(Args, Debug)]
pub struct CatalogArgs {
    #[command(subcommand)]
    pub command: CatalogCommand,
}

#[derive(Subcommand, Debug)]
pub enum CatalogCommand {
    #[command(about = "Pull AppGallery app metadata and localized listings to a local directory")]
    Pull(PullArgs),
    #[command(about = "Push local AppGallery metadata and localized listings back to the store")]
    Push(PushArgs),
}

pub async fn execute(args: &CatalogArgs, global: &GlobalArgs) -> Result<()> {
    match &args.command {
        CatalogCommand::Pull(pull_args) => pull::execute(pull_args, global).await,
        CatalogCommand::Push(push_args) => push::execute(push_args, global).await,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppCatalogInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_type: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_type: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grand_child_type: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_free: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish_country: Option<String>,
}

impl AppCatalogInfo {
    pub fn from_remote(app_id: &str, info: &AppInfo) -> Self {
        Self {
            app_id: Some(app_id.to_string()),
            default_lang: info.default_lang.clone(),
            parent_type: info.parent_type,
            child_type: info.child_type,
            grand_child_type: info.grand_child_type,
            privacy_policy: info.privacy_policy.clone(),
            is_free: info.is_free,
            publish_country: info.publish_country.clone(),
        }
    }

    pub fn changed_fields(&self, remote: &AppInfo) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if self
            .default_lang
            .as_deref()
            .is_some_and(|v| remote.default_lang.as_deref() != Some(v))
        {
            fields.push("defaultLang");
        }
        if self
            .parent_type
            .is_some_and(|v| remote.parent_type != Some(v))
        {
            fields.push("parentType");
        }
        if self
            .child_type
            .is_some_and(|v| remote.child_type != Some(v))
        {
            fields.push("childType");
        }
        if self
            .grand_child_type
            .is_some_and(|v| remote.grand_child_type != Some(v))
        {
            fields.push("grandChildType");
        }
        if self
            .privacy_policy
            .as_deref()
            .is_some_and(|v| remote.privacy_policy.as_deref() != Some(v))
        {
            fields.push("privacyPolicy");
        }
        if self.is_free.is_some_and(|v| remote.is_free != Some(v)) {
            fields.push("isFree");
        }
        if self
            .publish_country
            .as_deref()
            .is_some_and(|v| remote.publish_country.as_deref() != Some(v))
        {
            fields.push("publishCountry");
        }
        fields
    }

    pub fn to_update(&self) -> AppInfoUpdate {
        AppInfoUpdate {
            child_type: self.child_type,
            default_lang: self.default_lang.clone(),
            grand_child_type: self.grand_child_type,
            is_free: self.is_free,
            parent_type: self.parent_type,
            privacy_policy: self.privacy_policy.clone(),
            publish_country: self.publish_country.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LanguageCatalogInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_desc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_info: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_features: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro_pic: Option<String>,
}

impl LanguageCatalogInfo {
    pub fn from_remote(info: &LanguageInfo) -> Self {
        Self {
            lang: info.lang.clone(),
            app_name: info.app_name.clone(),
            app_desc: info.app_desc.clone(),
            brief_info: info.brief_info.clone(),
            new_features: info.new_features.clone(),
            icon: info.icon.clone(),
            intro_pic: info.intro_pic.clone(),
        }
    }

    pub fn changed_fields(&self, remote: &LanguageInfo) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if self
            .app_name
            .as_deref()
            .is_some_and(|v| remote.app_name.as_deref() != Some(v))
        {
            fields.push("appName");
        }
        if self
            .app_desc
            .as_deref()
            .is_some_and(|v| remote.app_desc.as_deref() != Some(v))
        {
            fields.push("appDesc");
        }
        if self
            .brief_info
            .as_deref()
            .is_some_and(|v| remote.brief_info.as_deref() != Some(v))
        {
            fields.push("briefInfo");
        }
        if self
            .new_features
            .as_deref()
            .is_some_and(|v| remote.new_features.as_deref() != Some(v))
        {
            fields.push("newFeatures");
        }
        if self
            .icon
            .as_deref()
            .is_some_and(|v| remote.icon.as_deref() != Some(v))
        {
            fields.push("icon");
        }
        if self
            .intro_pic
            .as_deref()
            .is_some_and(|v| remote.intro_pic.as_deref() != Some(v))
        {
            fields.push("introPic");
        }
        fields
    }

    pub fn present_fields(&self) -> Vec<&'static str> {
        [
            ("appName", self.app_name.is_some()),
            ("appDesc", self.app_desc.is_some()),
            ("briefInfo", self.brief_info.is_some()),
            ("newFeatures", self.new_features.is_some()),
            ("icon", self.icon.is_some()),
            ("introPic", self.intro_pic.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, present)| present.then_some(name))
        .collect()
    }

    pub fn to_update(&self, lang: &str) -> LanguageInfoUpdate {
        LanguageInfoUpdate {
            lang: lang.to_string(),
            app_name: self.app_name.clone(),
            app_desc: self.app_desc.clone(),
            brief_info: self.brief_info.clone(),
            new_features: self.new_features.clone(),
            icon: self.icon.clone(),
            intro_pic: self.intro_pic.clone(),
        }
    }
}
