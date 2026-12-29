//! Language files for the generated Inno Setup script.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

// jrsoftware/issrc is-7_2_0_0. Only translations marked for 6.5.0+.
// Entries are (locale, path under Files/Languages, SHA-256 of the raw file).
const REVISION: &str = "75c2dabe2ad63bb3960facb7c52fd5f0d53529d3";
const ENGLISH: &str = r#"Name: "english"; MessagesFile: "compiler:Default.isl""#;

// Keep the original filter for Liquid templates. Other codes have always
// passed through to custom templates, which can supply their own files.
#[rustfmt::skip]
const LEGACY: &[(&str, &str, &str)] = &[
    ("bg", "Bulgarian.isl", "5a8165257e6cd6afcd2f938224085946944b9b7526151bc5cde4a50e9bafa060"),
    ("ca", "Catalan.isl", "dd8bb37666ff51f0f022cfc49e829cd8b716281787dc9c7de59abc56f426d25b"),
    ("co", "Corsican.isl", "d34e22abac35e405277a042efd2f0bc9038c88d61a6e08e3333c712ca0b24c19"),
    ("cs", "Czech.isl", "9ed3e0927ea3540d953a66957a8cd0bd6440accd67655e1f564e281f4a9a3340"),
    ("da", "Danish.isl", "db71823e6737e7a1adea89f4e82884c0c2a397e21665cfee747982e27c683571"),
    ("de", "German.isl", "36090e2ad4895d0f59c4716925a9739ecc9fb4fa2a7c0dc066ffcfb953d6ed59"),
    ("es", "Spanish.isl", "cb071274c70d7de4b774b306c6750edef7e8b662f71bb551333a7ed84c5a2634"),
    ("fi", "Finnish.isl", "f729b72280d7ecf2432bd9f55ec832ecabef1a719c5718dd048e1e8f0aad165a"),
    ("fr", "French.isl", "5dd8367b662b7f250bbfb6859e32a5ff98ac98a677bc1211f635d287e23cb801"),
    ("he", "Hebrew.isl", "bf4cab68df1937b63c0ee35011e4db65ccb7e7e0d17185bed8ddbfe7bc910444"),
    ("hy", "Armenian.isl", "e505a7d1d640c51eff472b66086bee1518859249469ff41d61f1db8866f78577"),
    ("is", "Icelandic.isl", "bd971880a17e257615f37ac355523ecf755066c2f6f70777522f8a96f5d3a5e8"),
    ("it", "Italian.isl", "20636321f14d4c525cd2965242f765dcb772826a07ad9b224e6e6cacf232d8c8"),
    ("ja", "Japanese.isl", "4b5b3343eaf1a04c768979e92648e9080b2d0888f187c7a4300cc7ac89b2fc22"),
    ("nl", "Dutch.isl", "5d59c3fa0634858e226e04af6337b135bc4ffe27b0469bb4bb4b4139e04a7de9"),
    ("no", "Norwegian.isl", "e4cdeecf5d4dc760e802d65a4c07307c3670d7aa8516851a1bbcaacb0328df04"),
    ("pl", "Polish.isl", "15f719b42c5fda5a4798b92ad38d090372e1d27c9658278148c7506a3d1f8191"),
    ("pt", "Portuguese.isl", "ec0ca3839b9ab94672b4969deec13db6cc297aa3504c1bf1a725019d3dc7ba7c"),
    ("ru", "Russian.isl", "0def13d0a979bd3d062ef7ce960264df17f908fb62af46bb81970e2abee53919"),
    ("sk", "Slovak.isl", "b1780bd55477bde4834e77d388dbac2b73e2e0d50ea0d0afffa618e8e7942531"),
    ("sl", "Slovenian.isl", "26c230a05fee4fa7eccc425757ed641c8fdb7ee5a202b426b36a75e6b5a53f42"),
    ("tr", "Turkish.isl", "5a27f42d9f9c2ced4b105e82e6bfd4a8e2dc08fdc12dc742fb7196be02c52a8f"),
    ("uk", "Ukrainian.isl", "c8ae082e671796bd399245e42fe3def7cb1c28d15270c6bd75c52f9fa62bcd1b"),
    ("zh_Hans", "ChineseSimplified.isl", "e0b0b350e2245f3c5e65586dfe43d574f6e7f06f2261149aba284954b3fc9a8d"),
];

#[rustfmt::skip]
const ADDITIONAL: &[(&str, &str, &str)] = &[
    ("ab", "Unofficial/Abkhazian.isl", "b9fd4a33b49c07b05545a5744abf2184e828f0892e81ac691f61705c89986283"),
    ("af", "Unofficial/Afrikaans.isl", "d5a6b93d01654baadcc7d93bf705129aa8f8e829a6c527d1b89826c45c52def6"),
    ("ar", "Arabic.isl", "5cfbd5fe899f7c8d9fe86b17168d8f54d86a367e2ad785fca8e557759aed660e"),
    ("el", "Unofficial/Greek.isl", "bea2f7732bc6d9d908b938dbd11fd26f659deb02c7b6b30853dc2064408198bd"),
    ("en_GB", "Unofficial/EnglishBritish.isl", "09ebc862cdd4e33c79028390f0c3c442be9e314a34c09732406364ef85250938"),
    ("eo", "Unofficial/Esperanto.isl", "f113d2eca03fa07c6804de346058598e9c114eba42dc3243f416fc04fb357069"),
    ("eu", "Unofficial/Basque.isl", "720691adc2c1002de5a59bb2d474e30c66017821302017ef64d42964770b62e7"),
    ("fa", "Unofficial/Farsi.isl", "9d8c569388478d71702ac9e17461f24f1842b9ac1ee6cc146ba6d14964e66520"),
    ("gl", "Unofficial/Galician.isl", "a4b61d0c96e6478a9063f05d60242f80cdb2dd5255d63e697c03471182d18f7c"),
    ("hr", "Unofficial/Croatian.isl", "da7323027cada9d0b7333f1252b60fd31d3584b06bd1a1a89a19d4ae3efde02e"),
    ("hu", "Hungarian.isl", "3c5b78926266224cf35a235d595a626c0e2ae5acecd9b4e6baa1a3bc71f6fe1a"),
    ("id", "Unofficial/Indonesian.isl", "06232efff765902ddf7be78e39f1c5471b7e35f4c7c537deeb76692f3b5e208d"),
    ("ko", "Korean.isl", "53bc596325fa967cfc9321a3e95fdcabe209735e2c9d88f05325dad313ebb5cb"),
    ("lt", "Lithuanian.isl", "c624a7d6e1fc796278d3506d8bf4ffbd4080724fc55ab2451b51a65171b2bfa6"),
    ("pt_BR", "BrazilianPortuguese.isl", "d0bddd148bf2e8ba999e0b40a6429d0711bc6476c2c5eac9c3da2b9ac88a4be4"),
    ("sr_Cyrl", "Unofficial/SerbianCyrillic.isl", "23a6440318f312765034b75e9b4371230b9f313e76fcf1e56c5e86d8d7196143"),
    ("sr_Latn", "Unofficial/SerbianLatin.isl", "841c5e269b3cd434c5a00e29fb1ef71c8d9f4ee03515f10cce3d8e9f5f4c1d26"),
    ("sv", "Swedish.isl", "46abd3cfd3337bc5c40ae502844d7460c88735289e4b3715d39a0ac7f9eb906b"),
    ("ta", "Tamil.isl", "cc57534bb50f98abab57c5814ce800e7910374ccee37d47555432a8c08151184"),
    ("th", "Thai.isl", "57ac6d49ac482c17edf1259b995077aa250f6c1b777e6f2b21e5d498c6584f66"),
    ("uz", "Uzbek.isl", "5ae6e4f008c70e4cb1af3dfc016ea1a5806b3d1494f3ca9839e7f3d5a28139a1"),
    ("vi", "Unofficial/Vietnamese.isl", "1ed7f5580df3a302a6955c72ddbfa8e3c3e24d5ed22ea85f55bad548859b3a19"),
    ("zh_Hant", "ChineseTraditional.isl", "031684fc769259291fd563338b5abe20b7753c88ab5a2976b83a80788deb8455"),
];

pub(super) fn custom_locales(locales: &[String], iscc: &str) -> Vec<String> {
    let dir = Path::new(iscc).parent().filter(|_| iscc != "iscc");
    let mut available = Vec::new();
    for locale in locales {
        if let Some(dir) = dir {
            if locale == "en" && !dir.join("Default.isl").is_file() {
                continue;
            }
            if let Some((_, file, _)) = LEGACY.iter().find(|(code, _, _)| match *code {
                // Only the original "zh" spelling was filtered for custom templates.
                "zh_Hans" => locale == "zh",
                _ => code == locale,
            }) {
                let file = dir.join("Languages").join(file);
                if !file.is_file() {
                    eprintln!(
                        "[fastforge] Language file not found, skipping locale {locale:?}: {}",
                        file.display()
                    );
                    continue;
                }
            }
        }
        available.push(locale.clone());
    }
    if available.is_empty() {
        available.push("en".into());
    }
    available
}

pub(super) fn render(
    locales: &[String],
    iscc: &str,
    pkg_dir: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> String {
    let compiler = if iscc == "iscc" {
        crate::doctor::probe::find_executable_in_path(
            "ISCC.exe",
            env("PATH").as_deref().map(std::ffi::OsStr::new),
            None,
        )
    } else {
        Some(PathBuf::from(iscc))
    };
    let dir = compiler.as_deref().and_then(Path::parent);
    let cache = env("FASTFORGE_TOOLS_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".fastforge/tools")))
        .map(|root| root.join("inno-setup").join(REVISION));
    let offline = env("INNO_SETUP_NO_DOWNLOAD")
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"));

    // Older compilers use a different message set. Keep their installed
    // translations, but do not mix them with cached or downloaded 6.5+ files.
    let legacy = std::cell::LazyCell::new(|| {
        dir.and_then(|dir| std::fs::read_to_string(dir.join("Default.isl")).ok())
            .and_then(|text| {
                let (_, version) = text.lines().next()?.split_once("Inno Setup version 6.")?;
                version.split('.').next()?.parse::<u32>().ok()
            })
            .is_some_and(|minor| minor < 5)
    });
    render_entries(locales, dir, |source, file, digest| {
        if *legacy {
            return Err("automatic translation downloads require Inno Setup 6.5 or later".into());
        }
        let bytes = translation(cache.as_deref(), file, digest, || {
            if offline {
                return Err("downloads disabled by INNO_SETUP_NO_DOWNLOAD".into());
            }
            download(source)
        })?;
        // The .iss lives next to the staged application. Relative paths avoid
        // quoting cache paths and keep compiler inputs out of the payload.
        std::fs::write(pkg_dir.with_file_name(file), bytes).map_err(|e| e.to_string())
    })
}

fn render_entries(
    locales: &[String],
    dir: Option<&Path>,
    mut stage: impl FnMut(&'static str, &str, &str) -> Result<(), String>,
) -> String {
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for locale in locales {
        let normalized = locale.replace('-', "_").to_ascii_lowercase();
        let code = match normalized.as_str() {
            "en_us" => "en",
            "pt_pt" => "pt",
            "zh" | "zh_cn" => "zh_hans",
            "zh_tw" => "zh_hant",
            code => code,
        };
        if !seen.insert(code.to_owned()) {
            continue;
        }
        if code == "en" {
            entries.push(ENGLISH.to_owned());
            continue;
        }
        let Some(&(_, source, digest)) = LEGACY
            .iter()
            .chain(ADDITIONAL)
            .find(|(key, _, _)| key.eq_ignore_ascii_case(code))
        else {
            eprintln!(
                "[fastforge] Unsupported Inno Setup locale {locale:?}, skipping it. Use script_template for custom languages."
            );
            continue;
        };
        let file = source.strip_prefix("Unofficial/").unwrap_or(source);
        let name = file.trim_end_matches(".isl").to_ascii_lowercase();
        let path = match dir {
            // Let ISCC resolve its own files if we cannot locate the compiler.
            None => format!(r"compiler:Languages\{file}"),
            Some(dir) if dir.join("Languages").join(file).is_file() => {
                format!(r"compiler:Languages\{file}")
            }
            Some(dir) if dir.join("Languages/Unofficial").join(file).is_file() => {
                format!(r"compiler:Languages\Unofficial\{file}")
            }
            Some(_) => {
                if let Err(err) = stage(source, file, digest) {
                    eprintln!("[fastforge] Missing {file}, skipping locale {locale:?}: {err}");
                    continue;
                }
                file.to_owned()
            }
        };
        entries.push(format!(r#"Name: "{name}"; MessagesFile: "{path}""#));
    }
    if entries.is_empty() {
        if !locales.is_empty() {
            eprintln!(
                "[fastforge] No requested installer languages available, falling back to English."
            );
        }
        return ENGLISH.to_owned();
    }
    entries.join("\n")
}

fn translation(
    cache: Option<&Path>,
    file: &str,
    digest: &str,
    fetch: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let valid = |bytes: &[u8]| hex::encode(Sha256::digest(bytes)) == digest;
    if let Some(dir) = cache
        && let Ok(bytes) = std::fs::read(dir.join(file))
        && valid(&bytes)
    {
        return Ok(bytes);
    }
    let bytes = fetch()?;
    if !valid(&bytes) {
        return Err("SHA-256 mismatch".into());
    }
    if let Some(dir) = cache {
        let save = || -> std::io::Result<()> {
            std::fs::create_dir_all(dir)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(&bytes)?;
            temp.persist(dir.join(file))?;
            Ok(())
        };
        if let Err(err) = save() {
            eprintln!("[fastforge] Could not cache {file}: {err}");
        }
    }
    Ok(bytes)
}

fn download(source: &'static str) -> Result<Vec<u8>, String> {
    eprintln!("[fastforge] Downloading Inno Setup translation {source} from jrsoftware/issrc");
    // The CLI runs under Tokio. Keep blocking reqwest off its runtime.
    std::thread::spawn(move || -> Result<_, Box<dyn std::error::Error + Send + Sync>> {
        let url = format!("https://raw.githubusercontent.com/jrsoftware/issrc/{REVISION}/Files/Languages/{source}");
        let response = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?
            .get(url)
            .send()?
            .error_for_status()?;
        let mut bytes = Vec::new();
        response.take(128 * 1024).read_to_end(&mut bytes)?;
        Ok(bytes)
    })
    .join()
    .map_err(|_| "language download thread failed".to_owned())?
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_script_codes_and_legacy_aliases_share_one_entry_per_script() {
        let expected = r#"Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "chinesetraditional"; MessagesFile: "compiler:Languages\ChineseTraditional.isl""#;
        for codes in [
            &["zh_Hans", "zh_Hant"][..],
            &["zh", "zh_TW"],
            &["zh-CN", "zh-TW"],
            &["zh", "zh_Hans", "zh-Hans", "zh_Hant", "zh_TW", "zh-Hant"],
        ] {
            let locales = codes
                .iter()
                .map(|&code| code.to_owned())
                .collect::<Vec<_>>();
            assert_eq!(
                render_entries(&locales, None, |_, _, _| unreachable!()),
                expected
            );
        }
    }

    #[test]
    fn custom_templates_receive_original_chinese_codes() {
        let tmp = tempfile::tempdir().unwrap();
        let iscc = tmp.path().join("ISCC.exe");
        let locales = ["zh", "zh_TW", "zh_Hans", "zh_Hant"].map(String::from);
        assert_eq!(
            custom_locales(&locales, iscc.to_str().unwrap()),
            locales[1..]
        );
        std::fs::create_dir(tmp.path().join("Languages")).unwrap();
        std::fs::write(tmp.path().join("Languages/ChineseSimplified.isl"), "").unwrap();
        assert_eq!(custom_locales(&locales, iscc.to_str().unwrap()), locales);
    }

    #[test]
    fn only_missing_known_languages_are_staged_once_in_request_order() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir_all(dir.join("Languages/Unofficial")).unwrap();
        std::fs::write(dir.join("Languages/Unofficial/Vietnamese.isl"), "").unwrap();
        let mut calls = Vec::new();
        let locales = ["vi", "zh-CN", "zh", "xx", "en", "pt_BR"].map(String::from);
        let lines = render_entries(&locales, Some(dir), |source, _, _| {
            calls.push(source);
            if source == "BrazilianPortuguese.isl" {
                return Err("network error".into());
            }
            Ok(())
        });
        assert_eq!(calls, ["ChineseSimplified.isl", "BrazilianPortuguese.isl"]);
        assert_eq!(
            lines,
            r#"Name: "vietnamese"; MessagesFile: "compiler:Languages\Unofficial\Vietnamese.isl"
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl""#
        );
    }

    #[test]
    fn unknown_and_unavailable_locales_fall_back_to_english() {
        let tmp = tempfile::tempdir().unwrap();
        let iscc = tmp.path().join("ISCC.exe");
        let stage = tmp.path().join("s");
        for locales in [vec![], vec!["unknown".into()], vec!["pt_BR".into()]] {
            let result = render(&locales, iscc.to_str().unwrap(), &stage, |key| match key {
                "FASTFORGE_TOOLS_DIR" => Some(tmp.path().display().to_string()),
                "INNO_SETUP_NO_DOWNLOAD" => Some("1".into()),
                _ => None,
            });
            assert_eq!(result, ENGLISH);
        }
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[test]
    fn older_compilers_keep_installed_languages_only() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(
            dir.join("Default.isl"),
            "\u{feff}; *** Inno Setup version 6.4.0+ English messages ***",
        )
        .unwrap();
        std::fs::create_dir(dir.join("Languages")).unwrap();
        std::fs::write(dir.join("Languages/Portuguese.isl"), "").unwrap();
        let lines = render(
            &["pt".into(), "pt_BR".into()],
            dir.join("ISCC.exe").to_str().unwrap(),
            &dir.join("s"),
            |_| None,
        );
        assert_eq!(
            lines,
            r#"Name: "portuguese"; MessagesFile: "compiler:Languages\Portuguese.isl""#
        );
    }

    #[test]
    fn downloads_and_cache_hits_must_match_the_pinned_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let file = "test.isl";
        let bytes = b"expected translation";
        let digest = hex::encode(Sha256::digest(bytes));
        let load = |fetch: fn() -> Result<Vec<u8>, String>| {
            translation(Some(tmp.path()), file, &digest, fetch)
        };
        assert!(load(|| Ok(b"wrong".to_vec())).is_err());
        assert!(!tmp.path().join(file).exists());
        std::fs::write(tmp.path().join(file), "corrupt").unwrap();
        assert!(load(|| Err("offline".into())).is_err());
        assert_eq!(
            load(|| Ok(b"expected translation".to_vec())).unwrap(),
            bytes
        );
        assert_eq!(
            load(|| panic!("cache hit must not download")).unwrap(),
            bytes
        );
    }

    #[test]
    #[ignore = "downloads pinned translations from GitHub"]
    fn downloaded_languages_are_staged_beside_the_script_and_reused_offline() {
        let tmp = tempfile::tempdir().unwrap();
        let compiler = tmp.path().join("compiler/ISCC.exe");
        let stage = tmp.path().join("s");
        std::fs::create_dir(&stage).unwrap();
        for (offline, codes) in [
            (false, ["pt_BR", "zh_Hans", "zh_Hant", "vi"]),
            (true, ["pt_BR", "zh", "zh_TW", "vi"]),
        ] {
            let locales = codes.map(String::from);
            let lines = render(
                &locales,
                compiler.to_str().unwrap(),
                &stage,
                |key| match key {
                    "FASTFORGE_TOOLS_DIR" => Some(tmp.path().display().to_string()),
                    "INNO_SETUP_NO_DOWNLOAD" => Some(offline.to_string()),
                    _ => None,
                },
            );
            for file in [
                "BrazilianPortuguese.isl",
                "ChineseSimplified.isl",
                "ChineseTraditional.isl",
                "Vietnamese.isl",
            ] {
                assert!(
                    lines.contains(&format!(r#"MessagesFile: "{file}""#)),
                    "{lines}"
                );
                let path = tmp.path().join(file);
                assert!(
                    std::fs::read_to_string(&path)
                        .unwrap()
                        .contains("[LangOptions]")
                );
                std::fs::remove_file(path).unwrap();
            }
            assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 0);
            assert!(!compiler.parent().unwrap().exists());
        }
    }
}
