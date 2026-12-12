pub mod pull;
pub mod push;

use crate::cli::GlobalArgs;
use crate::types::BaseListing;
use anyhow::Result;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const DEFAULT_CATALOG_ROOT: &str = ".fastforge/stores/msstore";

#[derive(Args, Debug)]
pub struct CatalogArgs {
    #[command(subcommand)]
    pub command: CatalogCommand,
}

#[derive(Subcommand, Debug)]
pub enum CatalogCommand {
    #[command(about = "Pull Microsoft Store listings and images to local files")]
    Pull(pull::PullArgs),
    #[command(about = "Push local listings and images to Microsoft Store")]
    Push(push::PushArgs),
}

pub async fn execute(args: &CatalogArgs, global: &GlobalArgs) -> Result<()> {
    match &args.command {
        CatalogCommand::Pull(pull_args) => pull::execute(pull_args, global).await,
        CatalogCommand::Push(push_args) => push::execute(push_args, global).await,
    }
}

/// Editable store listing fields stored in `listings/<locale>.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogListing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev_studio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended_hardware: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub minimum_hardware: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright_and_trademark_info: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_terms: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_contact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website_url: Option<String>,
}

impl CatalogListing {
    pub fn from_base_listing(base: &BaseListing) -> Self {
        Self {
            title: base.title.clone(),
            description: base.description.clone(),
            short_description: base.short_description.clone(),
            short_title: base.short_title.clone(),
            sort_title: base.sort_title.clone(),
            voice_title: base.voice_title.clone(),
            dev_studio: base.dev_studio.clone(),
            release_notes: base.release_notes.clone(),
            features: base.features.clone(),
            keywords: base.keywords.clone(),
            recommended_hardware: base.recommended_hardware.clone(),
            minimum_hardware: base.minimum_hardware.clone(),
            copyright_and_trademark_info: base.copyright_and_trademark_info.clone(),
            license_terms: base.license_terms.clone(),
            privacy_policy: base.privacy_policy.clone(),
            support_contact: base.support_contact.clone(),
            website_url: base.website_url.clone(),
        }
    }

    /// Applies local listing values onto `base` while preserving `images` and
    /// any unknown Partner Center fields in `base.extra`.
    pub fn apply_to_base_listing(&self, base: &mut BaseListing) {
        base.title = self.title.clone();
        base.description = self.description.clone();
        base.short_description = self.short_description.clone();
        base.short_title = self.short_title.clone();
        base.sort_title = self.sort_title.clone();
        base.voice_title = self.voice_title.clone();
        base.dev_studio = self.dev_studio.clone();
        base.release_notes = self.release_notes.clone();
        base.features = self.features.clone();
        base.keywords = self.keywords.clone();
        base.recommended_hardware = self.recommended_hardware.clone();
        base.minimum_hardware = self.minimum_hardware.clone();
        base.copyright_and_trademark_info = self.copyright_and_trademark_info.clone();
        base.license_terms = self.license_terms.clone();
        base.privacy_policy = self.privacy_policy.clone();
        base.support_contact = self.support_contact.clone();
        base.website_url = self.website_url.clone();
    }

    /// Returns field names whose values differ between `remote` and `self`.
    pub fn diff_fields(&self, remote: &CatalogListing) -> Vec<String> {
        let local_map = to_field_map(self);
        let remote_map = to_field_map(remote);
        let mut keys = BTreeMap::new();
        for k in local_map.keys().chain(remote_map.keys()) {
            keys.insert(k.clone(), ());
        }
        keys.into_keys()
            .filter(|key| local_map.get(key) != remote_map.get(key))
            .collect()
    }
}

fn to_field_map(listing: &CatalogListing) -> BTreeMap<String, Value> {
    match serde_json::to_value(listing) {
        Ok(Value::Object(map)) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    }
}

const KNOWN_IMAGE_TYPES: &[(&str, &str)] = &[
    ("desktop_screenshots", "Screenshot"),
    ("mobile_screenshots", "MobileScreenshot"),
    ("xbox_screenshots", "XboxScreenshot"),
    ("surface_hub_screenshots", "SurfaceHubScreenshot"),
    ("hololens_screenshots", "HoloLensScreenshot"),
    ("store_logo_9x16", "StoreLogo9x16"),
    ("store_logo_square", "StoreLogoSquare"),
    ("icon", "Icon"),
    ("promotional_art_16x9", "PromotionalArt16x9"),
    ("promotional_art_9x16", "PromotionalArt9x16"),
    (
        "featured_promotional_square_art",
        "FeaturedPromotionalSquareArt",
    ),
    ("branded_key_art", "BrandedKeyArt"),
    ("titled_hero_art", "TitledHeroArt"),
    ("box_art", "BoxArt"),
    ("poster_art", "PosterArt"),
];

pub fn image_type_to_slug(image_type: &str) -> String {
    for &(slug, api_name) in KNOWN_IMAGE_TYPES {
        if api_name.eq_ignore_ascii_case(image_type) {
            return slug.to_string();
        }
    }
    let mut slug = String::new();
    for (idx, ch) in image_type.chars().enumerate() {
        if ch.is_uppercase() && idx > 0 {
            slug.push('_');
        }
        slug.push(ch.to_ascii_lowercase());
    }
    slug
}

pub fn slug_to_image_type(slug: &str) -> String {
    for &(known_slug, api_name) in KNOWN_IMAGE_TYPES {
        if known_slug.eq_ignore_ascii_case(slug) {
            return api_name.to_string();
        }
    }
    slug.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_type_slug_roundtrips() {
        for &(slug, api_name) in KNOWN_IMAGE_TYPES {
            assert_eq!(image_type_to_slug(api_name), slug);
            assert_eq!(slug_to_image_type(slug), api_name);
        }
        assert_eq!(image_type_to_slug("CustomBanner"), "custom_banner");
        assert_eq!(slug_to_image_type("custom_banner"), "CustomBanner");
    }

    #[test]
    fn computes_field_level_diff() {
        let remote = CatalogListing {
            title: Some("App".to_string()),
            description: Some("Old".to_string()),
            keywords: vec!["a".to_string()],
            ..Default::default()
        };
        let local = CatalogListing {
            title: Some("App".to_string()),
            description: Some("New".to_string()),
            release_notes: Some("Bug fixes".to_string()),
            keywords: vec!["a".to_string()],
            ..Default::default()
        };
        assert_eq!(
            local.diff_fields(&remote),
            vec!["description".to_string(), "releaseNotes".to_string()]
        );
    }
}
