use anyhow::{Result, anyhow};
use clap::{Args, Subcommand, ValueEnum};
use fastforge_core::signing::android::{
    AndroidArtifactFormat, AndroidSignOptions, AndroidTools, AndroidVerifyOptions, KeyProperties,
    KeystoreInspectOptions, KeystoreSetupOptions, SigningSchemeConfig, clean_keystore_files,
    inspect_keystore, setup_keystore, sign_artifact, verify_artifact,
};
use fastforge_core::signing::{Redacted, SecretInput};
use std::path::PathBuf;

const KEYSTORE_PATH_ENVS: &[&str] = &["FASTFORGE_ANDROID_KEYSTORE", "ANDROID_KEYSTORE_PATH"];
const KEYSTORE_BASE64_ENVS: &[&str] = &[
    "FASTFORGE_ANDROID_KEYSTORE_BASE64",
    "ANDROID_KEYSTORE_BASE64",
];
const STORE_PASSWORD_ENVS: &[&str] = &[
    "FASTFORGE_ANDROID_STORE_PASSWORD",
    "ANDROID_STORE_PASSWORD",
    "KEYSTORE_PASSWORD",
];
const KEY_ALIAS_ENVS: &[&str] = &[
    "FASTFORGE_ANDROID_KEY_ALIAS",
    "ANDROID_KEY_ALIAS",
    "KEY_ALIAS",
];
const KEY_PASSWORD_ENVS: &[&str] = &[
    "FASTFORGE_ANDROID_KEY_PASSWORD",
    "ANDROID_KEY_PASSWORD",
    "KEY_PASSWORD",
];

/// Manage code signing keystores, credentials, and artifact signing.
#[derive(Args, Debug)]
pub struct SigningArgs {
    #[command(subcommand)]
    pub command: SigningCommand,
}

#[derive(Subcommand, Debug)]
pub enum SigningCommand {
    /// Configure Android keystores (`key.properties`), inspect certificates, and sign APK/AAB artifacts
    Android(AndroidSigningArgs),
}

#[derive(Args, Debug)]
pub struct AndroidSigningArgs {
    #[command(subcommand)]
    pub command: AndroidSigningCommand,
}

#[derive(Subcommand, Debug)]
pub enum AndroidSigningCommand {
    /// Decode/configure an Android keystore and write Gradle `key.properties`
    #[command(visible_alias = "init")]
    Setup(AndroidKeystoreSetupArgs),
    /// Inspect an Android keystore's aliases, SHA-1/SHA-256 fingerprints, and certificate expiry
    #[command(visible_aliases = ["check", "info"])]
    Inspect(AndroidKeystoreInspectArgs),
    /// Sign an Android `.apk` (`zipalign` + `apksigner`) or `.aab` (`jarsigner`)
    Sign(AndroidSignArgs),
    /// Verify the signature (and optional zip alignment) of a signed `.apk` or `.aab`
    Verify(AndroidVerifyArgs),
    /// Securely wipe and remove generated `key.properties` / keystore files (for CI cleanup)
    Clean(AndroidCleanArgs),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ArtifactFormatArg {
    Apk,
    Aab,
}

impl From<ArtifactFormatArg> for AndroidArtifactFormat {
    fn from(value: ArtifactFormatArg) -> Self {
        match value {
            ArtifactFormatArg::Apk => AndroidArtifactFormat::Apk,
            ArtifactFormatArg::Aab => AndroidArtifactFormat::Aab,
        }
    }
}

#[derive(Args, Debug)]
pub struct AndroidKeystoreSetupArgs {
    /// Path to an existing `.jks`/`.keystore`/`.p12` file (env: FASTFORGE_ANDROID_KEYSTORE, ANDROID_KEYSTORE_PATH).
    #[arg(
        long = "keystore",
        value_name = "PATH",
        conflicts_with = "keystore_base64"
    )]
    pub keystore: Option<PathBuf>,

    /// Base64-encoded keystore payload (env: FASTFORGE_ANDROID_KEYSTORE_BASE64, ANDROID_KEYSTORE_BASE64).
    #[arg(
        long = "keystore-base64",
        value_name = "BASE64",
        conflicts_with = "keystore"
    )]
    pub keystore_base64: Option<String>,

    /// Destination path when writing a decoded/copied keystore (default: `<props_dir>/upload-keystore.jks`).
    #[arg(long = "keystore-out", value_name = "PATH")]
    pub keystore_out: Option<PathBuf>,

    /// Output path for `key.properties` (default: `<project>/android/key.properties` or `<project>/key.properties`).
    #[arg(long = "properties", value_name = "PATH")]
    pub properties: Option<PathBuf>,

    /// Project root used to resolve default `key.properties` location (default: current directory).
    #[arg(long = "project-dir", value_name = "DIR")]
    pub project_dir: Option<PathBuf>,

    /// Keystore password (env: FASTFORGE_ANDROID_STORE_PASSWORD, ANDROID_STORE_PASSWORD, KEYSTORE_PASSWORD).
    #[arg(long = "store-password", value_name = "PASSWORD")]
    pub store_password: Option<String>,

    /// Key alias inside the keystore (env: FASTFORGE_ANDROID_KEY_ALIAS, ANDROID_KEY_ALIAS, KEY_ALIAS).
    #[arg(long = "key-alias", value_name = "ALIAS")]
    pub key_alias: Option<String>,

    /// Private key password; defaults to `--store-password` when omitted
    /// (env: FASTFORGE_ANDROID_KEY_PASSWORD, ANDROID_KEY_PASSWORD, KEY_PASSWORD).
    #[arg(long = "key-password", value_name = "PASSWORD")]
    pub key_password: Option<String>,

    /// Write `storeFile` in `key.properties` relative to this directory when possible.
    #[arg(long = "relative-to", value_name = "DIR")]
    pub relative_to: Option<PathBuf>,

    /// Overwrite existing keystore and `key.properties` files.
    #[arg(long = "force")]
    pub force: bool,

    /// Run `keytool` verification immediately after configuring the keystore.
    #[arg(long = "verify")]
    pub verify: bool,

    /// Fail verification if the signing certificate expires in fewer than this many days (requires `--verify`).
    #[arg(long = "min-validity-days", value_name = "DAYS")]
    pub min_validity_days: Option<i64>,

    /// Emit machine-readable JSON output (passwords are never included).
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct AndroidKeystoreInspectArgs {
    /// Load keystore path, password, and alias from an existing `key.properties` file.
    #[arg(long = "properties", value_name = "PATH")]
    pub properties: Option<PathBuf>,

    /// Path to a `.jks`/`.keystore`/`.p12` file (env: FASTFORGE_ANDROID_KEYSTORE, ANDROID_KEYSTORE_PATH).
    #[arg(
        long = "keystore",
        value_name = "PATH",
        conflicts_with = "keystore_base64"
    )]
    pub keystore: Option<PathBuf>,

    /// Base64-encoded keystore payload (env: FASTFORGE_ANDROID_KEYSTORE_BASE64, ANDROID_KEYSTORE_BASE64).
    #[arg(
        long = "keystore-base64",
        value_name = "BASE64",
        conflicts_with = "keystore"
    )]
    pub keystore_base64: Option<String>,

    /// Keystore password (env: FASTFORGE_ANDROID_STORE_PASSWORD, ANDROID_STORE_PASSWORD, KEYSTORE_PASSWORD).
    #[arg(long = "store-password", value_name = "PASSWORD")]
    pub store_password: Option<String>,

    /// Verify and display only this key alias (fails if absent).
    #[arg(long = "alias", alias = "key-alias", value_name = "ALIAS")]
    pub alias: Option<String>,

    /// Fail if a matched certificate is expired or expires in fewer than this many days.
    #[arg(long = "min-validity-days", value_name = "DAYS")]
    pub min_validity_days: Option<i64>,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct AndroidSignArgs {
    /// Path to the `.apk` or `.aab` artifact to sign.
    #[arg(value_name = "INPUT")]
    pub input: PathBuf,

    /// Output path for the signed artifact (default: `<stem>-signed.<ext>` unless `--in-place`).
    #[arg(
        short = 'o',
        long = "output",
        value_name = "PATH",
        conflicts_with = "in_place"
    )]
    pub output: Option<PathBuf>,

    /// Sign the input artifact in place (staged via a temporary file).
    #[arg(long = "in-place", conflicts_with = "output")]
    pub in_place: bool,

    /// Override artifact format (`apk` or `aab`); inferred from file extension by default.
    #[arg(long = "format", value_enum)]
    pub format: Option<ArtifactFormatArg>,

    /// Load keystore credentials from an existing `key.properties` file.
    #[arg(long = "properties", value_name = "PATH")]
    pub properties: Option<PathBuf>,

    /// Path to a `.jks`/`.keystore`/`.p12` file (env: FASTFORGE_ANDROID_KEYSTORE, ANDROID_KEYSTORE_PATH).
    #[arg(
        long = "keystore",
        value_name = "PATH",
        conflicts_with = "keystore_base64"
    )]
    pub keystore: Option<PathBuf>,

    /// Base64-encoded keystore payload (env: FASTFORGE_ANDROID_KEYSTORE_BASE64, ANDROID_KEYSTORE_BASE64).
    #[arg(
        long = "keystore-base64",
        value_name = "BASE64",
        conflicts_with = "keystore"
    )]
    pub keystore_base64: Option<String>,

    /// Keystore password (env: FASTFORGE_ANDROID_STORE_PASSWORD, ANDROID_STORE_PASSWORD, KEYSTORE_PASSWORD).
    #[arg(long = "store-password", value_name = "PASSWORD")]
    pub store_password: Option<String>,

    /// Key alias inside the keystore (env: FASTFORGE_ANDROID_KEY_ALIAS, ANDROID_KEY_ALIAS, KEY_ALIAS).
    #[arg(long = "key-alias", alias = "alias", value_name = "ALIAS")]
    pub key_alias: Option<String>,

    /// Private key password; defaults to store password
    /// (env: FASTFORGE_ANDROID_KEY_PASSWORD, ANDROID_KEY_PASSWORD, KEY_PASSWORD).
    #[arg(long = "key-password", value_name = "PASSWORD")]
    pub key_password: Option<String>,

    /// Skip `zipalign` before `apksigner` when signing APKs.
    #[arg(long = "no-align")]
    pub no_align: bool,

    /// Page alignment in KiB passed to `zipalign -P <KiB>` (e.g. `16` for Android 15+ 16 KB alignment).
    #[arg(long = "page-size", value_name = "KIB")]
    pub page_size: Option<u32>,

    /// Enable or disable APK Signature Scheme v1 (JAR signing).
    #[arg(long = "v1-signing-enabled", value_name = "BOOL")]
    pub v1_signing_enabled: Option<bool>,

    /// Enable or disable APK Signature Scheme v2.
    #[arg(long = "v2-signing-enabled", value_name = "BOOL")]
    pub v2_signing_enabled: Option<bool>,

    /// Enable or disable APK Signature Scheme v3.
    #[arg(long = "v3-signing-enabled", value_name = "BOOL")]
    pub v3_signing_enabled: Option<bool>,

    /// Enable or disable APK Signature Scheme v4.
    #[arg(long = "v4-signing-enabled", value_name = "BOOL")]
    pub v4_signing_enabled: Option<bool>,

    /// Minimum Android API level passed to `apksigner --min-sdk-version`.
    #[arg(long = "min-sdk-version", value_name = "API")]
    pub min_sdk_version: Option<u32>,

    /// Signature algorithm for AAB `jarsigner -sigalg` (auto-selected by `jarsigner` for the key type when omitted).
    #[arg(long = "sig-alg", value_name = "ALG")]
    pub sig_alg: Option<String>,

    /// Digest algorithm for AAB `jarsigner -digestalg` (default: `SHA-256`).
    #[arg(long = "digest-alg", value_name = "ALG")]
    pub digest_alg: Option<String>,

    /// Optional RFC 3161 timestamp authority URL for AAB `jarsigner -tsa`.
    #[arg(long = "tsa", value_name = "URL")]
    pub tsa_url: Option<String>,

    /// Skip post-signing signature verification.
    #[arg(long = "no-verify")]
    pub no_verify: bool,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct AndroidVerifyArgs {
    /// Path to the signed `.apk` or `.aab` artifact to verify.
    #[arg(value_name = "INPUT")]
    pub input: PathBuf,

    /// Override artifact format (`apk` or `aab`); inferred from file extension by default.
    #[arg(long = "format", value_enum)]
    pub format: Option<ArtifactFormatArg>,

    /// Also verify APK zip alignment via `zipalign -c`.
    #[arg(long = "check-alignment")]
    pub check_alignment: bool,

    /// Page alignment in KiB passed to `zipalign -c -P <KiB>` (e.g. `16`).
    #[arg(long = "page-size", value_name = "KIB")]
    pub page_size: Option<u32>,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct AndroidCleanArgs {
    /// Path to `key.properties` to wipe and remove (default: `<project>/android/key.properties` or `<project>/key.properties`).
    #[arg(long = "properties", value_name = "PATH")]
    pub properties: Option<PathBuf>,

    /// Explicit keystore file path to wipe and remove.
    #[arg(long = "keystore", value_name = "PATH")]
    pub keystore: Option<PathBuf>,

    /// Also wipe and remove the `storeFile` referenced inside `key.properties`.
    #[arg(long = "also-keystore")]
    pub also_keystore: bool,

    /// Project root used to resolve default `key.properties` location (default: current directory).
    #[arg(long = "project-dir", value_name = "DIR")]
    pub project_dir: Option<PathBuf>,

    /// Emit machine-readable JSON output.
    #[arg(long = "json")]
    pub json: bool,
}

pub async fn execute(args: &SigningArgs) -> Result<()> {
    match &args.command {
        SigningCommand::Android(android) => execute_android(android),
    }
}

fn execute_android(args: &AndroidSigningArgs) -> Result<()> {
    let tools = AndroidTools::new();
    match &args.command {
        AndroidSigningCommand::Setup(setup) => cmd_setup(setup, &tools),
        AndroidSigningCommand::Inspect(inspect) => cmd_inspect(inspect, &tools),
        AndroidSigningCommand::Sign(sign) => cmd_sign(sign, &tools),
        AndroidSigningCommand::Verify(verify) => cmd_verify(verify, &tools),
        AndroidSigningCommand::Clean(clean) => cmd_clean(clean),
    }
}

fn cmd_setup(args: &AndroidKeystoreSetupArgs, tools: &AndroidTools) -> Result<()> {
    let keystore = resolve_keystore_input(
        args.keystore.as_ref(),
        args.keystore_base64.as_deref(),
        None,
    )?;
    let store_password = resolve_required_secret(
        args.store_password.as_deref(),
        STORE_PASSWORD_ENVS,
        "store password (--store-password or FASTFORGE_ANDROID_STORE_PASSWORD)",
    )?;
    let key_alias = resolve_required_string(
        args.key_alias.as_deref(),
        KEY_ALIAS_ENVS,
        "key alias (--key-alias or FASTFORGE_ANDROID_KEY_ALIAS)",
    )?;
    let key_password =
        resolve_optional_secret(args.key_password.as_deref(), None, KEY_PASSWORD_ENVS);

    let project_dir = args
        .project_dir
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let options = KeystoreSetupOptions {
        keystore,
        keystore_output: args.keystore_out.clone(),
        properties_path: args.properties.clone(),
        project_dir,
        store_password,
        key_alias,
        key_password,
        force: args.force,
        verify: args.verify,
        min_validity_days: args.min_validity_days,
        relative_to: args.relative_to.clone(),
    };

    let result = setup_keystore(&options, tools)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!("Configured Android signing:");
        println!("  key.properties: {}", result.properties_path.display());
        println!(
            "  keystore:       {}{}",
            result.keystore_path.display(),
            if result.keystore_written {
                " (written)"
            } else {
                ""
            }
        );
        println!("  keyAlias:       {}", result.key_alias);
        if let Some(info) = &result.inspection {
            for entry in &info.entries {
                if let Some(sha1) = &entry.fingerprints.sha1 {
                    println!("  SHA-1:          {sha1}");
                }
                if let Some(sha256) = &entry.fingerprints.sha256 {
                    println!("  SHA-256:        {sha256}");
                }
                if let Some(days) = entry.expires_in_days {
                    println!("  validity:       {days} day(s) remaining");
                }
            }
        }
    }

    Ok(())
}

fn cmd_inspect(args: &AndroidKeystoreInspectArgs, tools: &AndroidTools) -> Result<()> {
    let props = args
        .properties
        .as_deref()
        .map(KeyProperties::load)
        .transpose()?;

    let keystore = resolve_keystore_input(
        args.keystore.as_ref(),
        args.keystore_base64.as_deref(),
        props.as_ref(),
    )?;
    let store_password = resolve_optional_secret(
        args.store_password.as_deref(),
        props.as_ref().map(|p| &p.store_password),
        STORE_PASSWORD_ENVS,
    )
    .ok_or_else(|| {
        anyhow!(
            "missing store password: pass --store-password, --properties, or set FASTFORGE_ANDROID_STORE_PASSWORD"
        )
    })?;
    let alias = args
        .alias
        .clone()
        .or_else(|| props.as_ref().map(|p| p.key_alias.clone()));

    let mut options = KeystoreInspectOptions::new(keystore, store_password);
    options.alias = alias;
    options.min_validity_days = args.min_validity_days;

    let info = inspect_keystore(&options, tools)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&info)?);
    } else {
        if let Some(path) = &info.keystore_path {
            println!("Keystore: {}", path.display());
        }
        if let Some(ks_type) = &info.keystore_type {
            println!("Type:     {ks_type}");
        }
        for entry in &info.entries {
            println!("\nAlias: {}", entry.alias);
            if let Some(kind) = &entry.entry_type {
                println!("  Entry type:  {kind}");
            }
            if let Some(owner) = &entry.owner {
                println!("  Owner:       {owner}");
            }
            if let Some(valid_from) = &entry.valid_from {
                println!("  Valid from:  {valid_from}");
            }
            if let Some(valid_until) = &entry.valid_until {
                let status = match (entry.expired, entry.expires_in_days) {
                    (Some(true), _) => " [EXPIRED]".to_string(),
                    (Some(false), Some(days)) => format!(" ({days} day(s) remaining)"),
                    _ => String::new(),
                };
                println!("  Valid until: {valid_until}{status}");
            }
            if let Some(sha1) = &entry.fingerprints.sha1 {
                println!("  SHA-1:       {sha1}");
            }
            if let Some(sha256) = &entry.fingerprints.sha256 {
                println!("  SHA-256:     {sha256}");
            }
            if let Some(alg) = &entry.public_key_algorithm {
                println!("  Key:         {alg}");
            }
        }
    }

    Ok(())
}

fn cmd_sign(args: &AndroidSignArgs, tools: &AndroidTools) -> Result<()> {
    let props = args
        .properties
        .as_deref()
        .map(KeyProperties::load)
        .transpose()?;

    let keystore = resolve_keystore_input(
        args.keystore.as_ref(),
        args.keystore_base64.as_deref(),
        props.as_ref(),
    )?;
    let store_password = resolve_optional_secret(
        args.store_password.as_deref(),
        props.as_ref().map(|p| &p.store_password),
        STORE_PASSWORD_ENVS,
    )
    .ok_or_else(|| {
        anyhow!(
            "missing store password: pass --store-password, --properties, or set FASTFORGE_ANDROID_STORE_PASSWORD"
        )
    })?;
    let key_alias = resolve_optional_string(
        args.key_alias.as_deref(),
        props.as_ref().map(|p| p.key_alias.as_str()),
        KEY_ALIAS_ENVS,
    );
    let key_password = resolve_optional_secret(
        args.key_password.as_deref(),
        props.as_ref().map(|p| &p.key_password),
        KEY_PASSWORD_ENVS,
    );

    let options = AndroidSignOptions {
        input: args.input.clone(),
        output: args.output.clone(),
        in_place: args.in_place,
        format: args.format.map(Into::into),
        keystore,
        store_password,
        key_alias,
        key_password,
        align: !args.no_align,
        page_size_kb: args.page_size,
        schemes: SigningSchemeConfig {
            v1: args.v1_signing_enabled,
            v2: args.v2_signing_enabled,
            v3: args.v3_signing_enabled,
            v4: args.v4_signing_enabled,
            min_sdk_version: args.min_sdk_version,
        },
        sig_alg: args.sig_alg.clone(),
        digest_alg: args.digest_alg.clone(),
        tsa_url: args.tsa_url.clone(),
        verify: !args.no_verify,
    };

    let result = sign_artifact(&options, tools)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!("Signed Android artifact:");
        println!("  input:    {}", result.input.display());
        println!("  output:   {}", result.output.display());
        println!("  format:   {:?}", result.format);
        if result.format == AndroidArtifactFormat::Apk {
            println!("  aligned:  {}", result.aligned);
        }
        if let Some(v) = &result.verification {
            println!("  verified: {}", v.verified);
            if let Some(apk) = &v.apk
                && !apk.schemes.is_empty()
            {
                println!("  schemes:  {}", apk.schemes.join(", "));
            }
        }
    }

    Ok(())
}

fn cmd_verify(args: &AndroidVerifyArgs, tools: &AndroidTools) -> Result<()> {
    let options = AndroidVerifyOptions {
        artifact: args.input.clone(),
        format: args.format.map(Into::into),
        check_alignment: args.check_alignment,
        page_size_kb: args.page_size,
    };

    let result = verify_artifact(&options, tools)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!("Artifact: {}", result.path.display());
        println!("Verified: {}", result.verified);
        if let Some(apk) = &result.apk {
            if !apk.schemes.is_empty() {
                println!("Schemes:  {}", apk.schemes.join(", "));
            }
            if let Some(aligned) = apk.aligned {
                println!("Aligned:  {aligned}");
            }
            for signer in &apk.signers {
                if let Some(subject) = &signer.subject {
                    println!("Signer:   {subject}");
                }
                if let Some(sha256) = &signer.sha256 {
                    println!("  SHA-256: {sha256}");
                }
            }
            if let Some(reason) = &apk.reason {
                println!("Reason:   {reason}");
            }
        }
        if let Some(aab) = &result.aab {
            for signer in &aab.signers {
                println!("Signer:   {signer}");
            }
            for warning in &aab.warnings {
                println!("Warning:  {warning}");
            }
            if let Some(reason) = &aab.reason {
                println!("Reason:   {reason}");
            }
        }
    }

    if !result.verified {
        return Err(anyhow!(
            "signature verification failed for `{}`",
            result.path.display()
        ));
    }

    Ok(())
}

fn cmd_clean(args: &AndroidCleanArgs) -> Result<()> {
    let project_dir = args
        .project_dir
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let props_path = args.properties.clone().unwrap_or_else(|| {
        fastforge_core::signing::android::keystore::default_properties_path(&project_dir)
    });

    let mut targets = Vec::new();
    if args.also_keystore
        && props_path.is_file()
        && let Ok(props) = KeyProperties::load(&props_path)
    {
        targets.push(props.store_file);
    }
    if let Some(ks) = &args.keystore
        && !targets.contains(ks)
    {
        targets.push(ks.clone());
    }
    if !targets.contains(&props_path) {
        targets.push(props_path);
    }

    let result = clean_keystore_files(&targets)?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        for path in &result.removed {
            println!("Removed: {}", path.display());
        }
        if result.removed.is_empty() {
            println!("No Android signing files found to remove.");
        }
    }
    Ok(())
}

fn resolve_keystore_input(
    path_flag: Option<&PathBuf>,
    b64_flag: Option<&str>,
    props: Option<&KeyProperties>,
) -> Result<SecretInput> {
    if let Some(path) = path_flag {
        return Ok(SecretInput::from_path(path));
    }
    if let Some(b64) = b64_flag {
        return Ok(SecretInput::from_base64(b64));
    }
    if let Some(p) = props {
        return Ok(SecretInput::from_path(&p.store_file));
    }
    for var in KEYSTORE_PATH_ENVS {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return Ok(SecretInput::from_path(val));
        }
    }
    for var in KEYSTORE_BASE64_ENVS {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return Ok(SecretInput::from_base64(val));
        }
    }
    Err(anyhow!(
        "missing Android keystore: pass --keystore, --keystore-base64, --properties, or set FASTFORGE_ANDROID_KEYSTORE / FASTFORGE_ANDROID_KEYSTORE_BASE64"
    ))
}

fn resolve_optional_string(
    flag: Option<&str>,
    from_props: Option<&str>,
    env_vars: &[&str],
) -> Option<String> {
    if let Some(val) = flag.map(str::trim).filter(|v| !v.is_empty()) {
        return Some(val.to_string());
    }
    if let Some(val) = from_props.map(str::trim).filter(|v| !v.is_empty()) {
        return Some(val.to_string());
    }
    for var in env_vars {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return Some(val);
        }
    }
    None
}

fn resolve_required_string(flag: Option<&str>, env_vars: &[&str], label: &str) -> Result<String> {
    resolve_optional_string(flag, None, env_vars).ok_or_else(|| anyhow!("missing {label}"))
}

fn resolve_optional_secret(
    flag: Option<&str>,
    from_props: Option<&Redacted<String>>,
    env_vars: &[&str],
) -> Option<Redacted<String>> {
    if let Some(val) = flag.filter(|v| !v.is_empty()) {
        return Some(Redacted::new(val.to_string()));
    }
    if let Some(val) = from_props.filter(|v| !v.is_empty()) {
        return Some(val.clone());
    }
    for var in env_vars {
        if let Ok(val) = std::env::var(var)
            && !val.is_empty()
        {
            return Some(Redacted::new(val));
        }
    }
    None
}

fn resolve_required_secret(
    flag: Option<&str>,
    env_vars: &[&str],
    label: &str,
) -> Result<Redacted<String>> {
    resolve_optional_secret(flag, None, env_vars).ok_or_else(|| anyhow!("missing {label}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use clap::Parser;
    use std::fs;

    #[derive(Parser, Debug)]
    struct TestCli {
        #[command(subcommand)]
        signing: SigningCommand,
    }

    #[test]
    fn parses_android_signing_subcommands_and_aliases() {
        let cli = TestCli::try_parse_from([
            "signing",
            "android",
            "init",
            "--keystore-base64",
            "ZmFrZQ==",
            "--store-password",
            "pass",
            "--key-alias",
            "upload",
            "--force",
            "--json",
        ])
        .unwrap();
        let SigningCommand::Android(android) = cli.signing;
        assert!(matches!(android.command, AndroidSigningCommand::Setup(_)));

        let cli = TestCli::try_parse_from([
            "signing",
            "android",
            "check",
            "--properties",
            "android/key.properties",
            "--min-validity-days",
            "30",
        ])
        .unwrap();
        let SigningCommand::Android(android) = cli.signing;
        assert!(matches!(android.command, AndroidSigningCommand::Inspect(_)));

        let cli = TestCli::try_parse_from([
            "signing",
            "android",
            "sign",
            "app-release-unsigned.apk",
            "--in-place",
            "--page-size",
            "16",
            "--v2-signing-enabled",
            "true",
            "--no-verify",
        ])
        .unwrap();
        let SigningCommand::Android(android) = cli.signing;
        match android.command {
            AndroidSigningCommand::Sign(s) => {
                assert!(s.in_place);
                assert_eq!(s.page_size, Some(16));
                assert_eq!(s.v2_signing_enabled, Some(true));
                assert!(s.no_verify);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = TestCli::try_parse_from([
            "signing",
            "android",
            "verify",
            "app-release.apk",
            "--check-alignment",
            "--json",
        ])
        .unwrap();
        let SigningCommand::Android(android) = cli.signing;
        assert!(matches!(android.command, AndroidSigningCommand::Verify(_)));
    }

    #[test]
    fn cli_setup_and_clean_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("android")).unwrap();

        let setup_args = AndroidKeystoreSetupArgs {
            keystore: None,
            keystore_base64: Some(STANDARD.encode(b"cli-test-keystore")),
            keystore_out: None,
            properties: None,
            project_dir: Some(temp.path().to_path_buf()),
            store_password: Some("secret=pass".to_string()),
            key_alias: Some("upload".to_string()),
            key_password: None,
            relative_to: None,
            force: false,
            verify: false,
            min_validity_days: None,
            json: true,
        };
        cmd_setup(&setup_args, &AndroidTools::default()).unwrap();

        let props_path = temp.path().join("android").join("key.properties");
        let ks_path = temp.path().join("android").join("upload-keystore.jks");
        assert!(props_path.is_file());
        assert!(ks_path.is_file());

        let clean_args = AndroidCleanArgs {
            properties: Some(props_path.clone()),
            keystore: None,
            also_keystore: true,
            project_dir: Some(temp.path().to_path_buf()),
            json: true,
        };
        cmd_clean(&clean_args).unwrap();
        assert!(!props_path.exists());
        assert!(!ks_path.exists());
    }
}
