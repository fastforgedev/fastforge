# Fastforge Skill

An Agent Skill for the [Fastforge CLI](../README.md) — it teaches Claude (Claude Code, Cowork, or any Agent-Skills-compatible harness) how to install, build, package, analyze, publish, and operate app stores with `fastforge`, including the sharp edges that are easy to get wrong without reading the docs.

## Coverage

The single [`fastforge`](fastforge/) skill covers the entire CLI:

- **Installation & setup**: installing/upgrading `fastforge`, toolchain prerequisites, `.fastforge/config.yaml`
- **Building & packaging**: `fastforge build`, `fastforge package`, builder routing (Flutter, Gradle, Xcode / CrossXcodeBuild, .NET), flavors, hooks, `make_config.yaml`, and the full platform/format matrix
- **Publishing**: `fastforge publish` across S3/MinIO/Qiniu/OSS/COS, fir.im, PGYER, Firebase, GitHub/Gitea Releases, App Store, Play Store, AppGallery, Vercel, APT/Pacman repos, AUR, and custom scripts
- **Store operations & catalog sync**: `fastforge appstore`, `googleplay`, `appgallery`, and `store` (builds, review submissions, tracks, metadata/screenshot catalog pull & push)
- **Workflows & analysis**: `.fastforge/workflows/*.yml` authoring/validation and `fastforge analyze` reports

## Layout

```text
skills/
└── fastforge/
    ├── SKILL.md
    └── references/
        ├── analyze.md
        ├── android.md
        ├── appgallery.md
        ├── appstore.md
        ├── catalog.md
        ├── config.md
        ├── googleplay.md
        ├── ios.md
        ├── macos.md
        ├── other-platforms.md
        ├── publishers.md
        └── workflow.md
```

## Installing

Install with the [`skills`](https://skills.sh) CLI:

```bash
npx skills add fastforgedev/fastforge
```

Add `-g` to install globally (for every project) instead of into the current project:

```bash
npx skills add fastforgedev/fastforge -g
```

To remove:

```bash
npx skills remove fastforge
```

After installing, start a new session and ask something Fastforge handles — e.g. "package this Flutter project as a dmg" or "upload dist/app.aab to the internal track" — the skill triggers on its own.

## Scope and source of truth

Content is distilled from the Fastforge CLI documentation ([`docs/en`](../docs/en/)) and the CLI implementation (`0.7.x`). When the CLI and this skill disagree, trust `fastforge <command> --help` and update the skill.
