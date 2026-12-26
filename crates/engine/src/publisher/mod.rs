mod appgallery;
mod appstore;
mod aur;
mod cloudflare_pages;
mod common;
mod custom;
mod fir;
mod firebase;
mod firebase_hosting;
mod gitea;
mod github;
mod gitlab;
mod msstore;
mod netlify;
mod pgyer;
mod playstore;
mod repository;
mod s3;
mod vercel;
mod web_assets;

pub use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};

pub use appgallery::AppGalleryPublisher;
pub use appstore::AppStorePublisher;
pub use aur::AurPublisher;
pub use cloudflare_pages::CloudflarePagesPublisher;
pub use custom::CustomPublisher;
pub use fir::FirPublisher;
pub use firebase::FirebasePublisher;
pub use firebase_hosting::FirebaseHostingPublisher;
pub use gitea::GiteaPublisher;
pub use github::GitHubPublisher;
pub use gitlab::GitLabPublisher;
pub use msstore::MicrosoftStorePublisher;
pub use netlify::NetlifyPublisher;
pub use pgyer::PgyerPublisher;
pub use playstore::PlayStorePublisher;
pub use repository::{AptRepoPublisher, PacmanRepoPublisher};
pub use s3::{
    CosPublisher, MinioPublisher, OssPublisher, QiniuPublisher, R2Publisher, S3Publisher,
};
pub use vercel::VercelPublisher;
