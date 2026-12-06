pub mod git;
pub mod s3;

use crate::signing::SigningError;

/// Abstract encrypted-asset storage backend (Git repository or S3-compatible bucket).
pub trait SigningStorage {
    /// Lists relative object keys under `prefix` (e.g. `""`, `"certs/"`, `"profiles/"`).
    fn list(&self, prefix: &str) -> Result<Vec<String>, SigningError>;

    /// Reads raw bytes for `key`.
    fn get(&self, key: &str) -> Result<Vec<u8>, SigningError>;

    /// Writes raw bytes to `key`.
    fn put(&self, key: &str, data: &[u8]) -> Result<(), SigningError>;

    /// Deletes `key` from storage.
    fn delete(&self, key: &str) -> Result<(), SigningError>;

    /// Persists batched changes to the remote (e.g. `git commit && git push`; no-op for S3).
    fn commit(&self, message: &str) -> Result<(), SigningError>;
}
