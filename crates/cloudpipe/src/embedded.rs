// 运行期解压内嵌的 cloudflared。
//
// 构建脚本已验证资产摘要并写入 `OUT_DIR/cloudflared.gz`；这里只负责把
// 可信字节解压到 `<config_dir>/bin`，用 stamp 避免每次启动重复解压。
// 用户 `PATH` 上已有的 cloudflared 优先，不会被覆盖。

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use flate2::read::GzDecoder;

const EMBEDDED: &str = env!("CFP_CLOUDFLARED_EMBEDDED");
const ASSET: &str = env!("CFP_CLOUDFLARED_ASSET");
const VERSION: &str = env!("CFP_CLOUDFLARED_VERSION");
const SHA256: &str = env!("CFP_CLOUDFLARED_SHA256");
#[cfg(test)]
const PAYLOAD_SHA256: &str = env!("CFP_CLOUDFLARED_PAYLOAD_SHA256");
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cloudflared.gz"));

/// Identity of the embedded payload; the stamp stores all three fields.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EmbeddedMeta<'a> {
    pub(crate) asset: &'a str,
    pub(crate) version: &'a str,
    pub(crate) sha256: &'a str,
}

const META: EmbeddedMeta<'static> = EmbeddedMeta {
    asset: ASSET,
    version: VERSION,
    sha256: SHA256,
};

/// Makes sure the embedded binary is installed under `config_dir`.
///
/// Returns `None` when this build has no payload, or when the user already
/// has a `cloudflared` on `PATH` (the SDK will find that one itself).
pub(crate) async fn ensure(config_dir: &Path) -> Result<Option<PathBuf>> {
    if EMBEDDED != "1" || cloudpipe_sdk::find_in_path().is_some() {
        return Ok(None);
    }
    let dir = config_dir.to_path_buf();
    let path = tokio::task::spawn_blocking(move || install(&dir, PAYLOAD, &META))
        .await
        .context("joining the cloudflared extraction task")??;
    Ok(Some(path))
}

/// Decompresses `payload` into `<dir>/bin/cloudflared`, atomically.
///
/// The stamp contains the payload identity; when it matches an executable
/// on disk the payload is not even read, which is what keeps the second
/// and later starts cheap.
pub(crate) fn install(dir: &Path, payload: &[u8], meta: &EmbeddedMeta<'_>) -> Result<PathBuf> {
    let bin_dir = dir.join("bin");
    std::fs::create_dir_all(&bin_dir)
        .with_context(|| format!("cannot create {}", bin_dir.display()))?;
    let path = bin_dir.join(installed_name(meta));
    let stamp = bin_dir.join("cloudflared.stamp");
    let desired = format!(
        "{}
{}
{}
",
        meta.asset, meta.version, meta.sha256
    );

    let stamp_matches = std::fs::read_to_string(&stamp)
        .map(|value| value == desired)
        .unwrap_or(false);
    if stamp_matches && is_executable(&path) {
        return Ok(path);
    }

    // A content-addressed file may already have been published by a
    // concurrent run, or by an earlier run whose stamp was lost. It was
    // complete before its rename became visible, so reuse it rather than
    // replacing a file Windows may currently be running.
    if is_executable(&path) {
        write_stamp(&stamp, &desired)?;
        return Ok(path);
    }

    let temp = bin_dir.join(format!("cloudflared.part.{}", std::process::id()));
    let result = extract_into(payload, &temp)
        .and_then(|()| match std::fs::rename(&temp, &path) {
            Ok(()) => Ok(()),
            // The destination appeared between the check above and this
            // rename; if it is a complete executable, another process won
            // the race and its file is just as good.
            Err(_) if is_executable(&path) => Ok(()),
            Err(err) => Err(err).with_context(|| format!("cannot install {}", path.display())),
        })
        .and_then(|()| write_stamp(&stamp, &desired));

    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map(|()| path)
}

fn write_stamp(stamp: &Path, desired: &str) -> Result<()> {
    let temp = stamp.with_file_name(format!("cloudflared.stamp.{}", std::process::id()));
    std::fs::write(&temp, desired).with_context(|| format!("cannot write {}", temp.display()))?;
    std::fs::rename(&temp, stamp).with_context(|| format!("cannot publish {}", stamp.display()))?;
    Ok(())
}

fn extract_into(payload: &[u8], dest: &Path) -> Result<()> {
    let file =
        std::fs::File::create(dest).with_context(|| format!("cannot create {}", dest.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    let mut decoder = GzDecoder::new(payload);
    std::io::copy(&mut decoder, &mut writer).context("decompressing the embedded cloudflared")?;
    writer.flush().context("flushing the extracted binary")?;
    writer
        .get_ref()
        .sync_all()
        .context("fsyncing the extracted binary")?;
    drop(writer);
    make_executable(dest);
    Ok(())
}

fn installed_name(meta: &EmbeddedMeta<'_>) -> String {
    let digest = meta.sha256.get(..12).unwrap_or(meta.sha256);
    if cfg!(windows) {
        format!("cloudflared-{digest}.exe")
    } else {
        format!("cloudflared-{digest}")
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use sha2::Digest;

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn meta() -> EmbeddedMeta<'static> {
        EmbeddedMeta {
            asset: "test-asset",
            version: "1.0.0",
            sha256: "00",
        }
    }

    #[test]
    fn extracts_and_reuses_without_touching_the_payload_again() {
        let tmp = tempfile::tempdir().unwrap();
        let payload = gzip(b"fake-cloudflared");
        let first = install(tmp.path(), &payload, &meta()).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"fake-cloudflared");
        assert!(is_executable(&first));

        // An empty payload proves the stamp hit: nothing is decompressed.
        let second = install(tmp.path(), b"", &meta()).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn an_existing_content_addressed_file_is_reused_without_a_stamp() {
        let tmp = tempfile::tempdir().unwrap();
        let first = install(tmp.path(), &gzip(b"good"), &meta()).unwrap();
        std::fs::remove_file(tmp.path().join("bin/cloudflared.stamp")).unwrap();

        // The empty payload would fail to decompress; returning proves the
        // complete file was reused instead of overwritten.
        let second = install(tmp.path(), b"", &meta()).unwrap();
        assert_eq!(first, second);
        assert_eq!(std::fs::read(&second).unwrap(), b"good");
    }

    #[test]
    fn a_corrupt_payload_leaves_no_binary_or_stamp() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(install(tmp.path(), b"not gzip", &meta()).is_err());
        assert!(!tmp
            .path()
            .join("bin")
            .join(installed_name(&meta()))
            .exists());
        assert!(!tmp.path().join("bin/cloudflared.stamp").exists());
    }

    #[test]
    fn the_real_payload_matches_the_pinned_digest() {
        if EMBEDDED != "1" {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let installed = install(tmp.path(), PAYLOAD, &META).unwrap();
        let bytes = std::fs::read(installed).unwrap();
        assert!(bytes.len() > 1_000_000, "payload is suspiciously small");
        let actual = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        // The embedded bytes are the extracted binary. For a .tgz asset
        // (macOS) that is not the archive the pinned digest describes.
        assert_eq!(actual, PAYLOAD_SHA256);
        if META.asset.ends_with(".tgz") {
            assert_ne!(PAYLOAD_SHA256, META.sha256);
        } else {
            assert_eq!(PAYLOAD_SHA256, META.sha256);
        }
    }

    #[test]
    fn a_new_digest_installs_beside_the_old_one() {
        let tmp = tempfile::tempdir().unwrap();
        let first = install(tmp.path(), &gzip(b"old"), &meta()).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"old");
        assert!(first.to_string_lossy().contains("cloudflared-00"));

        let newer = EmbeddedMeta {
            version: "1.0.1",
            sha256: "11",
            ..meta()
        };
        let second = install(tmp.path(), &gzip(b"new"), &newer).unwrap();
        assert_ne!(first, second);
        // The old file may still be running on Windows, so it must survive.
        assert!(first.exists());
        assert_eq!(std::fs::read(&second).unwrap(), b"new");
    }
}
