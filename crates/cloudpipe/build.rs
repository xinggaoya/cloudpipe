// Build script: obtains the pinned cloudflared binary for the target
// platform, verifies its SHA-256 against the SDK's pinned table, and embeds
// it gzip-compressed in the cfp executable.
//
// Resolution order for the raw asset:
//   1. CFP_CLOUDFLARED_BUNDLE (a local file, still digest-verified)
//   2. vendor/cloudflared/<asset> (local cache; ignored by git)
//   3. download from the pinned GitHub release, with the mirror as fallback
//
// A missing asset is a hard build failure unless CFP_CLOUDFLARED_ALLOW_MISSING
// is set to 1, in which case the CLI falls back to the SDK's runtime
// downloader. Release builds never set that variable.

#![allow(missing_docs)]

include!("src/cloudflared_meta.rs");

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};

const GITHUB_BASE_URL: &str = "https://github.com/cloudflare/cloudflared/releases/download";
const DEFAULT_GITHUB_PROXY: &str = "https://v4.gh-proxy.org/";
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/cloudflared_meta.rs");
    println!("cargo:rerun-if-changed=../cloudpipe-sdk/src/binary.rs");
    for var in [
        "CFP_CLOUDFLARED_BUNDLE",
        "CFP_CLOUDFLARED_ALLOW_MISSING",
        "CFP_GITHUB_PROXY",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let target = env::var("TARGET").expect("TARGET");
    let allow_missing = env::var("CFP_CLOUDFLARED_ALLOW_MISSING").as_deref() == Ok("1");

    let asset = match target_asset(&target) {
        Some(asset) => asset,
        None => {
            let message = format!(
                "no embedded cloudflared for target `{target}`. \
                 Set CFP_CLOUDFLARED_ALLOW_MISSING=1 to build a runtime-download fallback."
            );
            if allow_missing {
                println!("cargo:warning={message}");
                emit_missing(&out_dir);
                return;
            }
            panic!("{message}");
        }
    };

    let sdk_source = fs::read_to_string(manifest_dir.join("../cloudpipe-sdk/src/binary.rs"))
        .expect("read crates/cloudpipe-sdk/src/binary.rs");
    let version = parse_version(&sdk_source).expect("parse CLOUDFLARED_VERSION");
    let digest = parse_digest(&sdk_source, asset)
        .unwrap_or_else(|| panic!("no pinned SHA-256 for {asset} in the SDK table"));

    let raw = match obtain_asset(&manifest_dir, version, asset, digest) {
        Ok(raw) => raw,
        Err(err) => {
            if allow_missing {
                println!("cargo:warning={err}; building without an embedded cloudflared");
                emit_missing(&out_dir);
                return;
            }
            panic!(
                "{err}\n\
                 Fix one of:\n\
                 - put the asset at vendor/cloudflared/{asset} (scripts/fetch-cloudflared.sh)\n\
                 - set CFP_CLOUDFLARED_BUNDLE=/path/to/{asset}\n\
                 - set CFP_GITHUB_PROXY to a reachable GitHub mirror"
            );
        }
    };

    let binary = if asset.ends_with(".tgz") {
        extract_tgz(&raw).unwrap_or_else(|err| panic!("extract {asset}: {err}"))
    } else {
        raw
    };
    // The pinned digest identifies the *downloaded asset*; on macOS that is
    // a .tgz archive, while the bytes we actually embed are the extracted
    // binary. Record both so tests and the stamp are unambiguous.
    let payload_digest = hex(&Sha256::digest(&binary));

    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(6));
    encoder
        .write_all(&binary)
        .expect("compress cloudflared payload");
    let payload = encoder.finish().expect("finish gzip payload");
    fs::write(out_dir.join("cloudflared.gz"), payload).expect("write cloudflared.gz");

    println!("cargo:rustc-env=CFP_CLOUDFLARED_ASSET={asset}");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_VERSION={version}");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_SHA256={digest}");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_PAYLOAD_SHA256={payload_digest}");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_EMBEDDED=1");
}

fn emit_missing(out_dir: &Path) {
    fs::write(out_dir.join("cloudflared.gz"), b"").expect("write empty cloudflared.gz");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_ASSET=");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_VERSION=");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_SHA256=");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_PAYLOAD_SHA256=");
    println!("cargo:rustc-env=CFP_CLOUDFLARED_EMBEDDED=0");
}

fn obtain_asset(
    manifest_dir: &Path,
    version: &str,
    asset: &str,
    digest: &str,
) -> Result<Vec<u8>, String> {
    if let Some(path) = env::var_os("CFP_CLOUDFLARED_BUNDLE") {
        let path = PathBuf::from(path);
        let bytes = fs::read(&path).map_err(|err| {
            format!(
                "cannot read CFP_CLOUDFLARED_BUNDLE {}: {err}",
                path.display()
            )
        })?;
        verify(asset, &bytes, digest)?;
        return Ok(bytes);
    }

    let vendor = manifest_dir.join("../../vendor/cloudflared").join(asset);
    if vendor.is_file() {
        let bytes =
            fs::read(&vendor).map_err(|err| format!("cannot read {}: {err}", vendor.display()))?;
        verify(asset, &bytes, digest)?;
        return Ok(bytes);
    }

    let direct = format!("{GITHUB_BASE_URL}/{version}/{asset}");
    let proxy = github_proxy();
    let mut urls = Vec::new();
    if !proxy.is_empty() {
        urls.push(format!("{proxy}/{direct}"));
    }
    urls.push(direct.clone());

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(600))
        .user_agent(&format!("cfp-build/{version}"))
        .build();

    let mut last = String::new();
    for url in urls {
        match agent.get(&url).call() {
            Ok(response) => {
                let mut bytes = Vec::new();
                if let Err(err) = response
                    .into_reader()
                    .take(MAX_ASSET_BYTES + 1)
                    .read_to_end(&mut bytes)
                {
                    last = format!("{url}: {err}");
                    continue;
                }
                if bytes.len() as u64 > MAX_ASSET_BYTES {
                    last = format!("{url}: asset exceeds {MAX_ASSET_BYTES} bytes");
                    continue;
                }
                match verify(asset, &bytes, digest) {
                    Ok(()) => {
                        // Warm the cache actions/cache persists across jobs and
                        // let later offline builds skip the download.
                        if let Some(parent) = vendor.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        let _ = fs::write(&vendor, &bytes);
                        return Ok(bytes);
                    }
                    Err(err) => {
                        last = format!("{url}: {err}");
                    }
                }
            }
            Err(err) => last = format!("{url}: {err}"),
        }
    }
    Err(format!("cannot obtain {asset}: {last}"))
}

fn github_proxy() -> String {
    match env::var("CFP_GITHUB_PROXY") {
        Ok(value) => value.trim().trim_end_matches('/').to_string(),
        Err(_) => DEFAULT_GITHUB_PROXY.trim_end_matches('/').to_string(),
    }
}

fn verify(asset: &str, bytes: &[u8], expected: &str) -> Result<(), String> {
    let actual = hex(&Sha256::digest(bytes));
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(format!(
            "{asset} checksum mismatch: expected {expected}, got {actual}"
        ))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn extract_tgz(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut archive = tar::Archive::new(GzDecoder::new(raw));
    let entries = archive.entries().map_err(|err| err.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|err| err.to_string())?;
        let path = entry.path().map_err(|err| err.to_string())?.into_owned();
        if path.file_name().is_some_and(|name| name == "cloudflared") {
            let mut bytes = Vec::new();
            entry
                .read_to_end(&mut bytes)
                .map_err(|err| err.to_string())?;
            return Ok(bytes);
        }
    }
    Err("archive does not contain a cloudflared binary".to_string())
}
