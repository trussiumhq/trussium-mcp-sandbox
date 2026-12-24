//! Signed worker-update verification and file activation primitives.
//!
//! This module deliberately does not download releases, restart the service, or
//! decide when a backup is safe to delete. Callers must verify health after
//! activation and call `rollback_update` on failure or `finalize_update` only
//! after the service has passed its health check.

use std::{
    cmp::Ordering,
    env, fs,
    fs::OpenOptions,
    io::{Read, Write},
    path::Path,
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const MAX_MANIFEST_BYTES: usize = 16 * 1024;
const MAX_ARTIFACT_BYTES: usize = 1024 * 1024 * 1024;
pub const UPDATE_PUBLIC_KEY_ENV: &str = "TRUSSIUM_UPDATE_PUBLIC_KEY";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UpdateManifest {
    pub schema: u32,
    pub version: String,
    pub target: String,
    pub artifact_name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignedUpdateManifest {
    /// Exact JSON bytes to verify. Signing the raw bytes avoids ambiguity about
    /// JSON key order or whitespace during signature validation.
    pub manifest: String,
    /// URL-safe base64 without padding, containing a 64-byte Ed25519 signature.
    pub signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedUpdate {
    manifest: UpdateManifest,
}

impl VerifiedUpdate {
    pub fn manifest(&self) -> &UpdateManifest {
        &self.manifest
    }
}

/// Load the release verification key from the worker environment.
///
/// Release packaging must provision the same non-secret public key used to
/// sign update manifests. Missing or malformed configuration fails closed.
pub fn configured_public_key() -> Result<Vec<u8>, String> {
    decode_configured_public_key(env::var(UPDATE_PUBLIC_KEY_ENV).ok().as_deref())
}

fn decode_configured_public_key(encoded: Option<&str>) -> Result<Vec<u8>, String> {
    let encoded = encoded
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("{UPDATE_PUBLIC_KEY_ENV} is not configured"))?;
    let key = URL_SAFE_NO_PAD
        .decode(encoded.trim())
        .map_err(|_| format!("{UPDATE_PUBLIC_KEY_ENV} is not valid URL-safe base64"))?;
    if key.len() != 32 {
        return Err(format!("{UPDATE_PUBLIC_KEY_ENV} must decode to 32 bytes"));
    }
    Ok(key)
}

/// Verify a detached Ed25519 signature, target, monotonic stable version,
/// artifact length, and SHA-256 before any file is staged.
pub fn verify_update(
    envelope_bytes: &[u8],
    public_key: &[u8],
    current_version: &str,
    expected_target: &str,
    artifact: &[u8],
) -> Result<VerifiedUpdate, String> {
    if public_key.len() != 32 {
        return Err("update public key must be exactly 32 bytes".into());
    }
    if envelope_bytes.is_empty() || envelope_bytes.len() > MAX_MANIFEST_BYTES {
        return Err("signed update manifest is empty or too large".into());
    }
    if artifact.is_empty() || artifact.len() > MAX_ARTIFACT_BYTES {
        return Err("update artifact is empty or exceeds the size limit".into());
    }

    let envelope: SignedUpdateManifest = serde_json::from_slice(envelope_bytes)
        .map_err(|_| "signed update manifest envelope is invalid JSON".to_owned())?;
    let signature = URL_SAFE_NO_PAD
        .decode(envelope.signature.as_bytes())
        .map_err(|_| "update signature is not valid URL-safe base64".to_owned())?;
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(envelope.manifest.as_bytes(), &signature)
        .map_err(|_| "update manifest signature verification failed".to_owned())?;

    let manifest: UpdateManifest = serde_json::from_str(&envelope.manifest)
        .map_err(|_| "signed update manifest body is invalid".to_owned())?;
    if manifest.schema != 1 {
        return Err("unsupported update manifest schema".into());
    }
    if manifest.target != expected_target {
        return Err("update artifact target does not match this worker".into());
    }
    if !safe_artifact_name(&manifest.artifact_name) {
        return Err("update artifact name is invalid".into());
    }
    let offered = StableVersion::parse(&manifest.version)
        .ok_or_else(|| "update version is not a stable x.y.z version".to_owned())?;
    if let Some(current_version) = current_version {
        let current = StableVersion::parse(current_version)
            .ok_or_else(|| "current worker version is not a stable x.y.z version".to_owned())?;
        if offered.cmp(&current) != Ordering::Greater {
            return Err("update version must be newer than the installed worker".into());
        }
    }
    if manifest.size != artifact.len() as u64 {
        return Err("update artifact size does not match signed manifest".into());
    }
    let expected_hash = decode_hex_digest(&manifest.sha256)
        .ok_or_else(|| "update SHA-256 must be 64 lowercase hexadecimal characters".to_owned())?;
    let actual_hash = Sha256::digest(artifact);
    if expected_hash.ct_eq(actual_hash.as_ref()).unwrap_u8() != 1 {
        return Err("update artifact SHA-256 does not match signed manifest".into());
    }
    Ok(VerifiedUpdate { manifest })
}

/// Production verification path. It fails closed when the worker has not been
/// provisioned with its pinned release verification key.
pub fn verify_configured_update(
    envelope_bytes: &[u8],
    current_version: &str,
    expected_target: &str,
    artifact: &[u8],
) -> Result<VerifiedUpdate, String> {
    let public_key = configured_public_key()?;
    verify_update(
        envelope_bytes,
        &public_key,
        current_version,
        expected_target,
        artifact,
    )
}

/// Verify a signed manifest against an on-disk artifact without loading a
/// potentially large release binary into memory. The file must already be
/// fully written and closed by the caller.
pub fn verify_configured_update_file(
    envelope_bytes: &[u8],
    current_version: &str,
    expected_target: &str,
    artifact_path: &Path,
) -> Result<VerifiedUpdate, String> {
    verify_update_file(
        envelope_bytes,
        &configured_public_key()?,
        current_version,
        expected_target,
        artifact_path,
    )
}

pub fn verify_update_file(
    envelope_bytes: &[u8],
    public_key: &[u8],
    current_version: &str,
    expected_target: &str,
    artifact_path: &Path,
) -> Result<VerifiedUpdate, String> {
    verify_artifact_file(
        envelope_bytes,
        public_key,
        Some(current_version),
        expected_target,
        artifact_path,
    )
}

/// Verify a signed release artifact for first installation. Unlike an upgrade,
/// the artifact need not be newer than an already installed version.
pub fn verify_install_file(
    envelope_bytes: &[u8],
    public_key: &[u8],
    expected_target: &str,
    artifact_path: &Path,
) -> Result<VerifiedUpdate, String> {
    verify_artifact_file(
        envelope_bytes,
        public_key,
        None,
        expected_target,
        artifact_path,
    )
}

fn verify_artifact_file(
    envelope_bytes: &[u8],
    public_key: &[u8],
    current_version: Option<&str>,
    expected_target: &str,
    artifact_path: &Path,
) -> Result<VerifiedUpdate, String> {
    if public_key.len() != 32 {
        return Err("update public key must be exactly 32 bytes".into());
    }
    let metadata = fs::symlink_metadata(artifact_path)
        .map_err(|error| format!("could not inspect update artifact: {error}"))?;
    if !metadata.file_type().is_file()
        || metadata.len() == 0
        || metadata.len() > MAX_ARTIFACT_BYTES as u64
    {
        return Err(
            "update artifact must be a non-empty regular file within the size limit".into(),
        );
    }
    let envelope: SignedUpdateManifest = serde_json::from_slice(envelope_bytes)
        .map_err(|_| "signed update manifest envelope is invalid JSON".to_owned())?;
    let signature = URL_SAFE_NO_PAD
        .decode(envelope.signature.as_bytes())
        .map_err(|_| "update signature is not valid URL-safe base64".to_owned())?;
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(envelope.manifest.as_bytes(), &signature)
        .map_err(|_| "update manifest signature verification failed".to_owned())?;
    let manifest: UpdateManifest = serde_json::from_str(&envelope.manifest)
        .map_err(|_| "signed update manifest body is invalid".to_owned())?;
    validate_manifest_metadata(&manifest, current_version, expected_target, metadata.len())?;
    let expected_hash = decode_hex_digest(&manifest.sha256)
        .ok_or_else(|| "update SHA-256 must be 64 lowercase hexadecimal characters".to_owned())?;
    let mut file = fs::File::open(artifact_path)
        .map_err(|error| format!("could not read update artifact: {error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("could not hash update artifact: {error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    if expected_hash.ct_eq(hasher.finalize().as_ref()).unwrap_u8() != 1 {
        return Err("update artifact SHA-256 does not match signed manifest".into());
    }
    Ok(VerifiedUpdate { manifest })
}

fn validate_manifest_metadata(
    manifest: &UpdateManifest,
    current_version: Option<&str>,
    expected_target: &str,
    artifact_len: u64,
) -> Result<(), String> {
    if manifest.schema != 1 {
        return Err("unsupported update manifest schema".into());
    }
    if manifest.target != expected_target {
        return Err("update artifact target does not match this worker".into());
    }
    if !safe_artifact_name(&manifest.artifact_name) {
        return Err("update artifact name is invalid".into());
    }
    let current = StableVersion::parse(current_version)
        .ok_or_else(|| "current worker version is not a stable x.y.z version".to_owned())?;
    let offered = StableVersion::parse(&manifest.version)
        .ok_or_else(|| "update version is not a stable x.y.z version".to_owned())?;
    if offered.cmp(&current) != Ordering::Greater {
        return Err("update version must be newer than the installed worker".into());
    }
    if manifest.size != artifact_len {
        return Err("update artifact size does not match signed manifest".into());
    }
    Ok(())
}

/// Write the already verified artifact to a new sibling file and sync its
/// contents before activation. The caller must call `verify_update` first.
pub fn stage_verified_artifact(
    current_binary: &Path,
    stage_path: &Path,
    artifact: &[u8],
    verified: &VerifiedUpdate,
) -> Result<(), String> {
    validate_sibling_paths(current_binary, stage_path)?;
    if artifact.len() as u64 != verified.manifest.size {
        return Err("staged artifact size differs from verified manifest".into());
    }
    let expected = decode_hex_digest(&verified.manifest.sha256)
        .ok_or_else(|| "verified manifest has an invalid digest".to_owned())?;
    let actual = Sha256::digest(artifact);
    if expected.ct_eq(actual.as_ref()).unwrap_u8() != 1 {
        return Err("staged artifact digest differs from verified manifest".into());
    }
    let current_meta = fs::symlink_metadata(current_binary)
        .map_err(|error| format!("could not inspect installed worker: {error}"))?;
    if !current_meta.file_type().is_file() {
        return Err("installed worker must be a regular file".into());
    }
    let mut staged = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(stage_path)
        .map_err(|error| format!("could not create staged worker: {error}"))?;
    if let Err(error) = staged.write_all(artifact).and_then(|_| staged.sync_all()) {
        drop(staged);
        let _ = fs::remove_file(stage_path);
        return Err(format!("could not durably stage worker: {error}"));
    }
    if let Err(error) = fs::set_permissions(stage_path, current_meta.permissions()) {
        drop(staged);
        let _ = fs::remove_file(stage_path);
        return Err(format!("could not set staged worker permissions: {error}"));
    }
    if let Err(error) = staged.sync_all() {
        drop(staged);
        let _ = fs::remove_file(stage_path);
        return Err(format!("could not sync staged worker metadata: {error}"));
    }
    Ok(())
}

/// Atomically move the installed binary aside and activate a sibling staged
/// file. On an activation error, this function attempts to restore the old
/// binary before returning. It does not restart or health-check the service.
pub fn activate_staged_update(
    current_binary: &Path,
    stage_path: &Path,
    backup_path: &Path,
) -> Result<(), String> {
    validate_sibling_paths(current_binary, stage_path)?;
    validate_sibling_paths(current_binary, backup_path)?;
    ensure_regular_file(current_binary, "installed worker")?;
    ensure_regular_file(stage_path, "staged worker")?;
    if fs::symlink_metadata(backup_path).is_ok() {
        return Err("update backup path already exists".into());
    }
    fs::rename(current_binary, backup_path)
        .map_err(|error| format!("could not preserve current worker for rollback: {error}"))?;
    if let Err(error) = fs::rename(stage_path, current_binary) {
        if let Err(restore_error) = fs::rename(backup_path, current_binary) {
            return Err(format!(
                "could not activate staged worker ({error}); rollback also failed ({restore_error})"
            ));
        }
        return Err(format!(
            "could not activate staged worker; previous worker restored: {error}"
        ));
    }
    sync_parent(current_binary)?;
    Ok(())
}

/// Restore the backup after a failed service restart or health check.
pub fn rollback_update(current_binary: &Path, backup_path: &Path) -> Result<(), String> {
    validate_sibling_paths(current_binary, backup_path)?;
    ensure_regular_file(backup_path, "update backup")?;
    let failed_path = current_binary.with_file_name(format!(
        ".{}.failed-update",
        current_binary
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    ));
    if current_binary.exists() {
        ensure_regular_file(current_binary, "installed worker")?;
        if fs::symlink_metadata(&failed_path).is_ok() {
            return Err("failed-update quarantine path already exists".into());
        }
        fs::rename(current_binary, &failed_path)
            .map_err(|error| format!("could not quarantine failed worker: {error}"))?;
    }
    if let Err(error) = fs::rename(backup_path, current_binary) {
        if failed_path.exists() {
            if let Err(restore_error) = fs::rename(&failed_path, current_binary) {
                return Err(format!(
                    "could not restore previous worker ({error}); failed worker restore also failed ({restore_error})"
                ));
            }
        }
        return Err(format!("could not restore previous worker: {error}"));
    }
    if failed_path.exists() {
        fs::remove_file(failed_path).map_err(|error| {
            format!("previous worker restored but failed binary cleanup failed: {error}")
        })?;
    }
    sync_parent(current_binary)?;
    Ok(())
}

/// Remove the rollback binary only after the caller has confirmed service
/// health. No health check is performed here.
pub fn finalize_update(backup_path: &Path) -> Result<(), String> {
    ensure_regular_file(backup_path, "update backup")?;
    fs::remove_file(backup_path).map_err(|error| format!("could not remove update backup: {error}"))
}

fn safe_artifact_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn decode_hex_digest(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    let mut digest = [0u8; 32];
    for (index, chunk) in value.as_bytes().chunks_exact(2).enumerate() {
        let hi = (chunk[0] as char).to_digit(16)? as u8;
        let lo = (chunk[1] as char).to_digit(16)? as u8;
        digest[index] = (hi << 4) | lo;
    }
    Some(digest)
}

fn validate_sibling_paths(first: &Path, second: &Path) -> Result<(), String> {
    let first_parent = first.parent().unwrap_or_else(|| Path::new("."));
    let second_parent = second.parent().unwrap_or_else(|| Path::new("."));
    if first_parent != second_parent || first.file_name().is_none() || second.file_name().is_none()
    {
        return Err("worker, staged, and backup paths must be siblings with filenames".into());
    }
    Ok(())
}

fn ensure_regular_file(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {label}: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err(format!("{label} must be a regular file"));
    }
    Ok(())
}

fn sync_parent(path: &Path) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    // Directory handles can be synced on Unix. Some platforms (notably
    // Windows) reject directory fsync, where successful file renames remain
    // the available durability guarantee.
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct StableVersion(u64, u64, u64);

impl StableVersion {
    fn parse(value: &str) -> Option<Self> {
        let normalized = value.strip_prefix('v').unwrap_or(value);
        let mut parts = normalized.split('.');
        let major = parse_component(parts.next()?)?;
        let minor = parse_component(parts.next()?)?;
        let patch = parse_component(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self(major, minor, patch))
    }
}

fn parse_component(value: &str) -> Option<u64> {
    if value.is_empty()
        || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    value.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use tempfile::tempdir;

    fn signed_manifest(version: &str, target: &str, artifact: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let seed = [7u8; 32];
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let manifest = UpdateManifest {
            schema: 1,
            version: version.into(),
            target: target.into(),
            artifact_name: "worker-test.bin".into(),
            sha256: format!("{:x}", Sha256::digest(artifact)),
            size: artifact.len() as u64,
        };
        let raw = serde_json::to_string(&manifest).unwrap();
        let signature = URL_SAFE_NO_PAD.encode(pair.sign(raw.as_bytes()).as_ref());
        let envelope = serde_json::to_vec(&SignedUpdateManifest {
            manifest: raw,
            signature,
        })
        .unwrap();
        (envelope, pair.public_key().as_ref().to_vec())
    }

    #[test]
    fn signed_manifest_checks_signature_target_version_and_artifact() {
        let artifact = b"worker-v2";
        let (envelope, key) = signed_manifest("v2.0.0", "macos-x86_64", artifact);
        let verified = verify_update(&envelope, &key, "1.9.9", "macos-x86_64", artifact).unwrap();
        assert_eq!(verified.manifest().version, "v2.0.0");
        assert!(verify_update(&envelope, &key, "2.0.0", "macos-x86_64", artifact).is_err());
        assert!(verify_update(&envelope, &key, "1.0.0", "macos-arm64", artifact).is_err());
        // Same-length tampering exercises the SHA-256 check rather than the
        // independent signed-size check.
        assert!(verify_update(&envelope, &key, "1.0.0", "macos-x86_64", b"worker-v3").is_err());
        assert!(
            verify_update(&envelope, &key, "1.0.0", "macos-x86_64", b"worker-v2-extra").is_err()
        );
        assert!(verify_update(&envelope, &key, "v1.0.0-rc.1", "macos-x86_64", artifact).is_err());
        assert!(verify_update(&envelope, &[0; 31], "1.0.0", "macos-x86_64", artifact).is_err());
    }

    #[test]
    fn invalid_signature_and_manifest_mutation_fail_closed() {
        let artifact = b"worker-v2";
        let (envelope, key) = signed_manifest("2.0.0", "linux-x86_64", artifact);
        let wrong_key = [9u8; 32];
        assert!(verify_update(&envelope, &wrong_key, "1.0.0", "linux-x86_64", artifact).is_err());
        let mut parsed: SignedUpdateManifest = serde_json::from_slice(&envelope).unwrap();
        parsed.manifest = parsed.manifest.replace("2.0.0", "9.0.0");
        let changed = serde_json::to_vec(&parsed).unwrap();
        assert!(verify_update(&changed, &key, "1.0.0", "linux-x86_64", artifact).is_err());
    }

    #[test]
    fn streamed_file_verification_checks_digest_and_rejects_symlinks() {
        let directory = tempdir().unwrap();
        let artifact_path = directory.path().join("worker.bin");
        let artifact = b"worker-v2-file";
        let (envelope, key) = signed_manifest("2.0.0", "test-target", artifact);
        fs::write(&artifact_path, artifact).unwrap();
        let verified =
            verify_update_file(&envelope, &key, "1.0.0", "test-target", &artifact_path).unwrap();
        assert_eq!(verified.manifest().version, "2.0.0");

        fs::write(&artifact_path, b"tampered-file!!").unwrap();
        assert!(
            verify_update_file(&envelope, &key, "1.0.0", "test-target", &artifact_path,).is_err()
        );

        #[cfg(unix)]
        {
            let link_path = directory.path().join("worker-link");
            std::os::unix::fs::symlink(&artifact_path, &link_path).unwrap();
            assert!(
                verify_update_file(&envelope, &key, "1.0.0", "test-target", &link_path,).is_err()
            );
        }
    }

    #[test]
    fn first_install_verification_accepts_signed_release_without_upgrade_comparison() {
        let directory = tempdir().unwrap();
        let artifact_path = directory.path().join("worker.bin");
        let artifact = b"worker-release";
        let (envelope, key) = signed_manifest("1.0.0", "test-target", artifact);
        fs::write(&artifact_path, artifact).unwrap();

        let verified = verify_install_file(&envelope, &key, "test-target", &artifact_path).unwrap();
        assert_eq!(verified.manifest().version, "1.0.0");
        assert!(
            verify_update_file(&envelope, &key, "1.0.0", "test-target", &artifact_path).is_err()
        );

        fs::write(&artifact_path, b"tampered-release").unwrap();
        assert!(verify_install_file(&envelope, &key, "test-target", &artifact_path).is_err());
        assert!(verify_install_file(&envelope, &key, "other-target", &artifact_path).is_err());
    }

    #[test]
    fn configured_key_rejects_missing_or_malformed_values() {
        assert!(
            decode_configured_public_key(None)
                .unwrap_err()
                .contains("not configured")
        );
        assert!(
            decode_configured_public_key(Some("  "))
                .unwrap_err()
                .contains("not configured")
        );
        assert!(decode_configured_public_key(Some("not-key")).is_err());
        assert!(decode_configured_public_key(Some(&URL_SAFE_NO_PAD.encode([0u8; 31]))).is_err());
        assert_eq!(
            decode_configured_public_key(Some(&URL_SAFE_NO_PAD.encode([0u8; 32]))).unwrap(),
            vec![0; 32]
        );
    }

    #[test]
    fn stage_activate_rollback_and_finalize_preserve_previous_binary() {
        let directory = tempdir().unwrap();
        let current = directory.path().join("worker");
        let staged = directory.path().join("worker.next");
        let backup = directory.path().join("worker.backup");
        fs::write(&current, b"old-worker").unwrap();
        let artifact = b"new-worker";
        let (envelope, key) = signed_manifest("2.0.0", "test-target", artifact);
        let verified = verify_update(&envelope, &key, "1.0.0", "test-target", artifact).unwrap();

        stage_verified_artifact(&current, &staged, artifact, &verified).unwrap();
        assert_eq!(fs::read(&staged).unwrap(), artifact);
        activate_staged_update(&current, &staged, &backup).unwrap();
        assert_eq!(fs::read(&current).unwrap(), artifact);
        assert_eq!(fs::read(&backup).unwrap(), b"old-worker");
        rollback_update(&current, &backup).unwrap();
        assert_eq!(fs::read(&current).unwrap(), b"old-worker");
        assert!(!backup.exists());

        let (envelope, key) = signed_manifest("2.0.0", "test-target", artifact);
        let verified = verify_update(&envelope, &key, "1.0.0", "test-target", artifact).unwrap();
        stage_verified_artifact(&current, &staged, artifact, &verified).unwrap();
        activate_staged_update(&current, &staged, &backup).unwrap();
        finalize_update(&backup).unwrap();
        assert_eq!(fs::read(&current).unwrap(), artifact);
        assert!(!backup.exists());
    }

    #[test]
    fn stage_rejects_non_sibling_paths_and_existing_stage() {
        let directory = tempdir().unwrap();
        let current = directory.path().join("worker");
        let staged = directory.path().join("worker.next");
        let other = directory.path().join("other").join("worker.next");
        fs::write(&current, b"old").unwrap();
        let artifact = b"new";
        let (envelope, key) = signed_manifest("2.0.0", "test-target", artifact);
        let verified = verify_update(&envelope, &key, "1.0.0", "test-target", artifact).unwrap();
        assert!(stage_verified_artifact(&current, &other, artifact, &verified).is_err());
        fs::write(&staged, b"already-present").unwrap();
        assert!(stage_verified_artifact(&current, &staged, artifact, &verified).is_err());
    }
}
