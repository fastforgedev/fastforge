//! Run Apple's codesign without changing system DNS or disabling secure timestamps.
use std::ffi::{OsStr, OsString};
use std::net::{Ipv4Addr, ToSocketAddrs};
use std::process::{Command, Stdio};

/// Sign one item. Retry only Apple's default timestamp request, leaving custom
/// timestamp servers, ad-hoc signatures and unrelated failures alone.
pub fn codesign(args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<(), String> {
    let args = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    sign_with(args, apple_addresses, |args| {
        let output = Command::new("codesign")
            .args(args)
            .env("LC_ALL", "C")
            .stdout(Stdio::inherit())
            .output()
            .map_err(|e| format!("Could not run codesign: {e}"))?;
        let message = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            return Err(format!("codesign ({}): {}", output.status, message.trim()));
        }
        eprint!("{message}");
        Ok(())
    })
}

fn apple_addresses() -> Result<Vec<Ipv4Addr>, String> {
    let addresses = ("timestamp.apple.com", 80)
        .to_socket_addrs()
        .map_err(|e| format!("Cannot resolve timestamp.apple.com: {e}"))?;
    let mut ips = Vec::new();
    for addr in addresses {
        if let std::net::IpAddr::V4(ip) = addr.ip()
            && !ips.contains(&ip)
        {
            ips.push(ip);
        }
    }
    Ok(ips)
}

fn sign_with(
    mut args: Vec<OsString>,
    resolve: impl FnOnce() -> Result<Vec<Ipv4Addr>, String>,
    mut run: impl FnMut(&[OsString]) -> Result<(), String>,
) -> Result<(), String> {
    let Err(mut error) = run(&args) else {
        return Ok(());
    };
    let Some(index) = args.iter().position(|arg| arg == "--timestamp") else {
        return Err(error);
    };
    let unavailable = |message: &str| message.contains("The timestamp service is not available");
    if !unavailable(&error)
        || args
            .windows(2)
            .any(|pair| pair[0] == "--sign" && pair[1] == "-")
    {
        return Err(error);
    }

    // The macOS timestamp service can select an unreachable AAAA record even
    // when an A record is usable. Keep codesign in charge of validating the TSA.
    let ips = resolve().map_err(|reason| format!("{error}\n{reason}"))?;
    for ip in ips.into_iter().take(2) {
        eprintln!("{error}\nRetrying the Apple timestamp request over IPv4 ({ip})");
        args[index] = format!("--timestamp=http://{ip}/ts01").into();
        match run(&args) {
            Ok(()) => return Ok(()),
            Err(e) if unavailable(&e) => error = e,
            Err(e) => return Err(e),
        }
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FAILURE: &str = "test.dylib: The timestamp service is not available.";

    fn args(flag: &str) -> Vec<OsString> {
        [
            "--force",
            "--sign",
            "Example",
            flag,
            "--options",
            "runtime",
            "Test App.app",
        ]
        .into_iter()
        .map(Into::into)
        .collect()
    }

    #[test]
    fn keeps_signature_options_and_retries_only_failed_item() {
        let mut calls = Vec::new();
        sign_with(
            args("--timestamp"),
            || Ok(vec![Ipv4Addr::new(192, 0, 2, 5)]),
            |argv| {
                calls.push(argv.to_vec());
                if calls.len() == 1 {
                    Err(FAILURE.into())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();
        assert_eq!(
            calls,
            [
                args("--timestamp"),
                args("--timestamp=http://192.0.2.5/ts01")
            ]
        );
    }

    #[test]
    fn avoids_dns_for_success_custom_servers_adhoc_and_other_errors() {
        let no_lookup = || panic!("unexpected DNS lookup");
        sign_with(args("--timestamp"), no_lookup, |_| Ok(())).unwrap();
        let mut adhoc = args("--timestamp");
        adhoc[2] = "-".into();
        for argv in [
            adhoc,
            args("--timestamp=none"),
            args("--timestamp=https://example.org"),
            vec![],
        ] {
            assert_eq!(
                sign_with(argv, no_lookup, |_| Err(FAILURE.into())).unwrap_err(),
                FAILURE
            );
        }
        assert_eq!(
            sign_with(args("--timestamp"), no_lookup, |_| Err(
                "missing identity".into()
            ))
            .unwrap_err(),
            "missing identity"
        );
    }

    #[test]
    fn no_downgrade_when_resolution_or_signing_fails() {
        for ips in [
            Err("DNS failed".into()),
            Ok(vec![]),
            Ok(vec![Ipv4Addr::new(192, 0, 2, 1); 3]),
        ] {
            let mut count = 0;
            let expected = if ips.as_ref().is_ok_and(|v| !v.is_empty()) {
                3
            } else {
                1
            };
            let err = sign_with(
                args("--timestamp"),
                || ips,
                |argv| {
                    count += 1;
                    assert!(!argv.iter().any(|arg| arg == "--timestamp=none"));
                    Err(FAILURE.into())
                },
            )
            .unwrap_err();
            assert!(err.contains(FAILURE));
            assert_eq!(count, expected);
        }
    }
}
