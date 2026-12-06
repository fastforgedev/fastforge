use crate::signing::SigningError;
use crate::signing::vault::{ProfileMetadata, extract_profile_metadata};
use fastforge_core::signing::{Redacted, TempSecretFile};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Default macOS directory where Xcode and `xcodebuild` read installed provisioning profiles.
pub fn default_profiles_dir() -> Result<PathBuf, SigningError> {
    let home = dirs::home_dir().ok_or_else(|| {
        SigningError::Io("unable to determine user home directory for Provisioning Profiles".into())
    })?;
    Ok(home.join("Library/MobileDevice/Provisioning Profiles"))
}

/// Imports a decrypted `.p12` certificate into the target macOS Keychain using a
/// `0600` temporary secret file that is zeroed and deleted on drop.
pub fn install_p12_certificate(
    p12_bytes: &[u8],
    p12_password: Option<&Redacted<String>>,
    keychain: Option<&Path>,
) -> Result<(), SigningError> {
    if !cfg!(target_os = "macos") {
        return Err(SigningError::UnsupportedPlatform(
            "importing .p12 certificates into Keychain is only supported on macOS (use --output-dir on other platforms)".into(),
        ));
    }

    let temp_p12 = TempSecretFile::from_bytes(p12_bytes, Some(".p12"))
        .map_err(|e| SigningError::Io(format!("failed to materialize temporary .p12: {e}")))?;

    let mut cmd = Command::new("security");
    cmd.arg("import").arg(temp_p12.path());

    if let Some(kc) = keychain {
        cmd.arg("-k").arg(kc);
    }

    let password = p12_password.map(|p| p.expose().as_str()).unwrap_or("");
    cmd.arg("-P").arg(password);
    cmd.args([
        "-T",
        "/usr/bin/codesign",
        "-T",
        "/usr/bin/security",
        "-T",
        "/usr/bin/productbuild",
    ]);

    let output = cmd.output().map_err(|e| {
        SigningError::CommandFailed(format!("failed to run `security import`: {e}"))
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(SigningError::CommandFailed(format!(
            "security import failed: {stderr}"
        )));
    }

    Ok(())
}

/// Installs a decrypted provisioning profile into `profiles_dir` named `<UUID>.<ext>`
/// (falling back to `fallback_filename` if the embedded plist does not contain a UUID).
pub fn install_provisioning_profile(
    profile_bytes: &[u8],
    fallback_filename: &str,
    profiles_dir: &Path,
) -> Result<(PathBuf, Option<ProfileMetadata>), SigningError> {
    std::fs::create_dir_all(profiles_dir).map_err(|e| {
        SigningError::Io(format!(
            "failed to create provisioning profiles dir {}: {e}",
            profiles_dir.display()
        ))
    })?;

    let meta = extract_profile_metadata(profile_bytes);
    let ext = Path::new(fallback_filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mobileprovision");

    let target_name = match meta.as_ref().and_then(|m| m.uuid.as_deref()) {
        Some(uuid) if !uuid.is_empty() => format!("{uuid}.{ext}"),
        _ => fallback_filename.to_string(),
    };

    let target_path = profiles_dir.join(target_name);
    std::fs::write(&target_path, profile_bytes).map_err(|e| {
        SigningError::Io(format!(
            "failed to install provisioning profile to {}: {e}",
            target_path.display()
        ))
    })?;

    Ok((target_path, meta))
}
