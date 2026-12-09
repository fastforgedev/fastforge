use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let out_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("openapi.yaml"));

    let yaml = fastforge_studio::openapi::openapi_yaml();
    std::fs::write(&out_path, yaml)?;
    println!("Exported OpenAPI spec to {}", out_path.display());
    Ok(())
}
