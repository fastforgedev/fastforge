mod appgallery;
mod appstore;
mod aur;
mod common;
mod custom;
mod fir;
mod firebase;
mod firebase_hosting;
mod gitea;
mod github;
mod msstore;
pub mod notify;
mod pgyer;
mod playstore;
mod repository;
mod s3;
pub mod symbols;
mod vercel;

pub use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};

pub use appgallery::AppGalleryPublisher;
pub use appstore::AppStorePublisher;
pub use aur::AurPublisher;
pub use custom::CustomPublisher;
pub use fir::FirPublisher;
pub use firebase::FirebasePublisher;
pub use firebase_hosting::FirebaseHostingPublisher;
pub use gitea::GiteaPublisher;
pub use github::GitHubPublisher;
pub use msstore::MicrosoftStorePublisher;
pub use notify::WebhookNotifyPublisher;
pub use pgyer::PgyerPublisher;
pub use playstore::PlayStorePublisher;
pub use repository::{AptRepoPublisher, PacmanRepoPublisher};
pub use s3::{CosPublisher, MinioPublisher, OssPublisher, QiniuPublisher, S3Publisher};
pub use symbols::{CrashlyticsPublisher, SentryPublisher};
pub use vercel::VercelPublisher;
