// Build-time metadata helpers shared by `build.rs` and unit tests.
//
// `build.rs` `include!`s this file so the target-to-asset mapping and the
// parser for the pinned metadata in the SDK live in exactly one place.
// The binary only compiles it under `cfg(test)`.

/// Maps a Rust target triple onto the upstream `cloudflared` release asset.
///
/// `None` means this build has no embedded asset for that target; the
/// caller decides whether that is a hard error or a fallback to the SDK's
/// runtime installer.
pub(crate) fn target_asset(triple: &str) -> Option<&'static str> {
    match triple {
        "x86_64-unknown-linux-gnu" | "x86_64-unknown-linux-musl" => {
            Some("cloudflared-linux-amd64")
        }
        "aarch64-unknown-linux-gnu" | "aarch64-unknown-linux-musl" => {
            Some("cloudflared-linux-arm64")
        }
        "armv7-unknown-linux-gnueabihf" | "armv7-unknown-linux-musleabihf" => {
            Some("cloudflared-linux-arm")
        }
        "x86_64-apple-darwin" => Some("cloudflared-darwin-amd64.tgz"),
        "aarch64-apple-darwin" => Some("cloudflared-darwin-arm64.tgz"),
        "x86_64-pc-windows-msvc" | "x86_64-pc-windows-gnu" => {
            Some("cloudflared-windows-amd64.exe")
        }
        "i686-pc-windows-msvc" | "i686-pc-windows-gnu" => {
            Some("cloudflared-windows-386.exe")
        }
        _ => None,
    }
}

/// Reads `pub const CLOUDFLARED_VERSION` out of the SDK source.
pub(crate) fn parse_version(source: &str) -> Option<&str> {
    const PREFIX: &str = "pub const CLOUDFLARED_VERSION: &str = \"";
    source.lines().find_map(|line| {
        line.trim()
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.strip_suffix("\";"))
    })
}

/// Reads the 64-hex SHA-256 pinned for `asset` out of the SDK source.
pub(crate) fn parse_digest<'a>(source: &'a str, asset: &str) -> Option<&'a str> {
    // Asset names also appear earlier in `ALL_ASSETS`; only the digest
    // table may be searched, or the first asset name would borrow the
    // digest that follows the last one in the list.
    let table = source.split("const ASSET_SHA256").nth(1)?;
    let needle = format!("\"{asset}\",");
    let mut lines = table.lines();
    while let Some(line) = lines.next() {
        if line.trim() != needle {
            continue;
        }
        for candidate in lines.by_ref() {
            let trimmed = candidate.trim();
            if let Some(digest) = trimmed
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix("\","))
            {
                if digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Some(digest);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_release_target() {
        assert_eq!(
            target_asset("x86_64-unknown-linux-musl"),
            Some("cloudflared-linux-amd64")
        );
        assert_eq!(
            target_asset("aarch64-unknown-linux-gnu"),
            Some("cloudflared-linux-arm64")
        );
        assert_eq!(
            target_asset("x86_64-apple-darwin"),
            Some("cloudflared-darwin-amd64.tgz")
        );
        assert_eq!(
            target_asset("aarch64-apple-darwin"),
            Some("cloudflared-darwin-arm64.tgz")
        );
        assert_eq!(
            target_asset("x86_64-pc-windows-msvc"),
            Some("cloudflared-windows-amd64.exe")
        );
        assert_eq!(
            target_asset("i686-pc-windows-msvc"),
            Some("cloudflared-windows-386.exe")
        );
        assert_eq!(target_asset("riscv64-unknown-linux-gnu"), None);
    }

    #[test]
    fn parses_the_pinned_metadata() {
        let source = include_str!("../../cloudpipe-sdk/src/binary.rs");
        assert_eq!(parse_version(source), Some("2025.11.1"));
        let digest = parse_digest(source, "cloudflared-linux-amd64").unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(
            parse_digest(source, "cloudflared-windows-amd64.exe"),
            Some("413f9b24dc6e61a455564651524f167b8ce29ac4ccd40703dea7af93cd37ed39")
        );
        assert_eq!(parse_digest(source, "cloudflared-nope"), None);
    }
}
