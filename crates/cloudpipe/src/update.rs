// 更新检查与显式升级。
//
// Startup only *notices* a newer release; replacement happens exclusively
// when the user runs `cfp update`, so a tunnel is never restarted under the
// user's feet.

use std::collections::HashMap;

use anyhow::{anyhow, bail, Context, Result};
use semver::Version;

use crate::ui;

const API_URL: &str = "https://api.github.com/repos/xinggaoya/cloudpipe/releases/latest";
const RELEASE_BASE: &str = "https://github.com/xinggaoya/cloudpipe/releases/download";
const DEFAULT_GITHUB_PROXY: &str = "https://v4.gh-proxy.org/";
const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
const DOWNLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
const MAX_CHECKSUMS_BYTES: u64 = 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;

/// One GitHub release, reduced to what the updater needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) tag: String,
    pub(crate) assets: Vec<String>,
}

/// Parses the subset of the GitHub release JSON the updater consumes.
pub(crate) fn parse_release(json: &str) -> Result<Release> {
    let value: serde_json::Value = serde_json::from_str(json).context("parsing release JSON")?;
    let tag = value
        .get("tag_name")
        .and_then(|tag| tag.as_str())
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| anyhow!("release has no tag_name"))?;
    let assets = value
        .get("assets")
        .and_then(|assets| assets.as_array())
        .map(|assets| {
            assets
                .iter()
                .filter_map(|asset| asset.get("name").and_then(|name| name.as_str()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        tag: tag.to_string(),
        assets,
    })
}

/// Maps a platform/arch pair onto the release asset this repo publishes.
pub(crate) fn cfp_asset_for(platform: &str, arch: &str) -> Option<&'static str> {
    match (platform, arch) {
        ("linux", "x86_64") => Some("cfp-linux-amd64"),
        ("linux", "aarch64") => Some("cfp-linux-arm64"),
        ("macos", "x86_64") => Some("cfp-darwin-amd64"),
        ("macos", "aarch64") => Some("cfp-darwin-arm64"),
        ("windows", "x86_64") => Some("cfp-windows-amd64.exe"),
        _ => None,
    }
}

/// Parses a `sha256sum`-style checksum file.
pub(crate) fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let digest = fields.next()?;
            let name = fields.next()?.trim_start_matches('*');
            Some((name.to_string(), digest.to_ascii_lowercase()))
        })
        .collect()
}

/// Whether `latest` is a newer release than `current`; unparsable tags are
/// never treated as newer.
pub(crate) fn is_newer(latest: &str, current: &str) -> bool {
    fn parse(value: &str) -> Option<Version> {
        Version::parse(value.trim().trim_start_matches('v')).ok()
    }
    match (parse(latest), parse(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// Prints a one-line notice when a newer release exists.
///
/// Every failure is silent by design: an offline run, a rate-limited API
/// or a repository without releases must not delay or break the command.
pub(crate) async fn check_and_notify() {
    if cfg!(debug_assertions) || std::env::var_os("CFP_NO_UPDATE").is_some() {
        return;
    }
    let client = match github_client(CHECK_TIMEOUT) {
        Ok(client) => client,
        Err(err) => {
            tracing::debug!("update check: cannot build client: {err}");
            return;
        }
    };
    let release = match latest_release(&client).await {
        Ok(release) => release,
        Err(err) => {
            tracing::debug!("update check: {err}");
            return;
        }
    };
    if is_newer(&release.tag, env!("CARGO_PKG_VERSION")) {
        eprintln!(
            "A newer cfp is available: {} (current v{}). Run `cfp update` to install it.",
            release.tag,
            env!("CARGO_PKG_VERSION")
        );
    }
}

/// Implements `cfp update [--check]`.
pub(crate) async fn run(check_only: bool) -> Result<()> {
    let client = github_client(DOWNLOAD_TIMEOUT)?;
    let release = match latest_release(&client).await {
        Ok(release) => release,
        Err(err)
            if err
                .downcast_ref::<reqwest::Error>()
                .and_then(reqwest::Error::status)
                .is_some_and(|status| status == reqwest::StatusCode::NOT_FOUND) =>
        {
            ui::note("No published cfp release found.");
            return Ok(());
        }
        Err(err) => return Err(err),
    };

    if check_only {
        println!(
            "latest: {}  current: v{}",
            release.tag,
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }

    if !is_newer(&release.tag, env!("CARGO_PKG_VERSION")) {
        ui::success("cfp is already up to date.");
        return Ok(());
    }

    // Never replace a developer's debug artifact with a release binary.
    if cfg!(debug_assertions) && std::env::var_os("CFP_UPDATE_ALLOW_DEBUG").is_none() {
        bail!(
            "refusing to replace a debug build — use a release binary, \
             or set CFP_UPDATE_ALLOW_DEBUG=1 if you really mean it"
        );
    }

    let asset = cfp_asset_for(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| anyhow!("unsupported platform for self-update"))?;
    if !release.assets.iter().any(|name| name == asset) {
        bail!(
            "release {} does not contain {asset}; available: {}",
            release.tag,
            release.assets.join(", ")
        );
    }
    if !release.assets.iter().any(|name| name == "SHA256SUMS") {
        bail!("release {} does not contain SHA256SUMS", release.tag);
    }

    let checksums_url = format!("{RELEASE_BASE}/{}/SHA256SUMS", release.tag);
    // The checksum is the integrity anchor; it must not arrive through the
    // same third-party mirror as the payload.
    let checksums = download(&client, &checksums_url, MAX_CHECKSUMS_BYTES, false).await?;
    let checksums = String::from_utf8(checksums).context("SHA256SUMS is not UTF-8")?;
    let expected = parse_sha256sums(&checksums)
        .remove(asset)
        .ok_or_else(|| anyhow!("SHA256SUMS has no entry for {asset}"))?;

    let asset_url = format!("{RELEASE_BASE}/{}/{asset}", release.tag);
    let bytes = download(&client, &asset_url, MAX_ASSET_BYTES, true).await?;
    let actual = sha256_hex(&bytes);
    if actual != expected {
        bail!("checksum mismatch for {asset}: expected {expected}, got {actual}");
    }

    install_update(&bytes, asset)?;
    ui::success(&format!(
        "Updated to {}. Restart cfp to use the new version.",
        release.tag
    ));
    Ok(())
}

async fn latest_release(client: &reqwest::Client) -> Result<Release> {
    let response = client.get(API_URL).send().await?;
    let response = response.error_for_status()?;
    let body = response.text().await?;
    parse_release(&body)
}

fn github_client(timeout: std::time::Duration) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(format!("cfp/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building the HTTP client")
}

/// Downloads a release file. `allow_proxy` puts the configured mirror first
/// and the canonical GitHub URL last; checksum files pass `false` so they
/// never share a trust channel with the payload.
async fn download(
    client: &reqwest::Client,
    url: &str,
    limit: u64,
    allow_proxy: bool,
) -> Result<Vec<u8>> {
    let mut last_error = None;
    for candidate in candidate_urls(url, allow_proxy) {
        match client.get(&candidate).send().await {
            Ok(response) => {
                let response = match response.error_for_status() {
                    Ok(response) => response,
                    Err(err) => {
                        last_error = Some(anyhow!("{candidate}: {err}"));
                        continue;
                    }
                };
                if let Some(length) = response.content_length() {
                    if length > limit {
                        last_error = Some(anyhow!("{candidate}: file exceeds {limit} bytes"));
                        continue;
                    }
                }
                match response.bytes().await {
                    Ok(bytes) if bytes.len() as u64 <= limit => return Ok(bytes.to_vec()),
                    Ok(_) => last_error = Some(anyhow!("{candidate}: file exceeds {limit} bytes")),
                    Err(err) => last_error = Some(anyhow!("{candidate}: {err}")),
                }
            }
            Err(err) => last_error = Some(anyhow!("{candidate}: {err}")),
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow!("no download sources available")))
}

fn candidate_urls(url: &str, allow_proxy: bool) -> Vec<String> {
    if !allow_proxy {
        return vec![url.to_string()];
    }
    let proxy = std::env::var("CFP_GITHUB_PROXY")
        .unwrap_or_else(|_| DEFAULT_GITHUB_PROXY.to_string())
        .trim()
        .trim_end_matches('/')
        .to_string();
    let mut urls = Vec::new();
    if !proxy.is_empty() {
        urls.push(format!("{proxy}/{url}"));
    }
    urls.push(url.to_string());
    urls
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn install_update(bytes: &[u8], asset: &str) -> Result<()> {
    // Keep the replacement beside the running executable: a rename across
    // filesystems fails, and Windows' replace also expects a local file.
    let exe = std::env::current_exe().context("cannot locate the running executable")?;
    let dir = exe.parent().unwrap_or_else(|| std::path::Path::new("."));
    let path = dir.join(format!(".cfp-update-{}", std::process::id()));
    std::fs::write(&path, bytes).with_context(|| format!("cannot write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("cannot chmod {}", path.display()))?;
    }
    let result = self_replace::self_replace(&path)
        .with_context(|| format!("cannot replace the running executable with {asset}"));
    let _ = std::fs::remove_file(&path);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_json_yields_tag_and_assets() {
        let json =
            r#"{"tag_name":"v0.3.1","assets":[{"name":"cfp-linux-amd64"},{"name":"SHA256SUMS"}]}"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.tag, "v0.3.1");
        assert!(release.assets.contains(&"cfp-linux-amd64".to_string()));
    }

    #[test]
    fn a_release_without_a_tag_is_rejected() {
        assert!(parse_release(r#"{"assets":[]}"#).is_err());
    }

    #[test]
    fn version_comparison_uses_semver() {
        assert!(is_newer("v0.3.1", "0.3.0"));
        assert!(!is_newer("v0.3.0", "0.3.0"));
        assert!(!is_newer("v0.2.9", "0.3.0"));
        assert!(!is_newer("not-a-version", "0.3.0"));
    }

    #[test]
    fn the_checksum_file_never_comes_from_a_mirror() {
        assert_eq!(
            candidate_urls("https://github.com/x/SHA256SUMS", false),
            vec!["https://github.com/x/SHA256SUMS"]
        );
    }

    #[test]
    fn checksums_are_parsed_by_file_name() {
        let text = "abc  cfp-linux-amd64\nDEF *cfp-windows-amd64.exe\n";
        let map = parse_sha256sums(text);
        assert_eq!(map["cfp-linux-amd64"], "abc");
        assert_eq!(map["cfp-windows-amd64.exe"], "def");
    }

    #[test]
    fn every_supported_target_has_an_update_asset() {
        for (os, arch, asset) in [
            ("linux", "x86_64", "cfp-linux-amd64"),
            ("linux", "aarch64", "cfp-linux-arm64"),
            ("macos", "x86_64", "cfp-darwin-amd64"),
            ("macos", "aarch64", "cfp-darwin-arm64"),
            ("windows", "x86_64", "cfp-windows-amd64.exe"),
        ] {
            assert_eq!(cfp_asset_for(os, arch), Some(asset));
        }
        assert_eq!(cfp_asset_for("linux", "riscv64"), None);
    }
}
