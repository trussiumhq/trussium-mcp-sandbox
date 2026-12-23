//! Opt-in, approval-gated self update for a Sandbox node.
//!
//! Updates are downloaded from the canonical Trussium GitHub release, bound to
//! a GitHub Actions Sigstore attestation, staged beside the running binary,
//! and activated by a short lived helper after the server drains. The MCP
//! connection necessarily drops during activation; the helper restarts the
//! same node and rolls back if its health endpoint does not return.

use std::{
    env,
    fs::{self, OpenOptions},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::GzDecoder;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sigstore_trust_root::TrustedRoot;
use sigstore_types::{Bundle, SignatureContent};
use sigstore_verify::{VerificationPolicy, Verifier};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tokio::time::sleep;

const REPOSITORY: &str = "trussiumhq/trussium-mcp-sandbox";
const MAX_DOWNLOAD_BYTES: usize = 256 * 1024 * 1024;
const MAX_BUNDLE_BYTES: usize = 16 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 512 * 1024 * 1024;
const HELPER_ARG: &str = "--trussium-update-helper";
static RESTART_REQUESTED: OnceLock<tokio::sync::Notify> = OnceLock::new();

pub fn restart_signal() -> &'static tokio::sync::Notify {
    RESTART_REQUESTED.get_or_init(tokio::sync::Notify::new)
}

pub fn enabled() -> bool {
    env::var("SANDBOX_ENABLE_SELF_UPDATE").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

pub fn available(fleet_mode: bool, has_approval_secret: bool) -> bool {
    enabled() && fleet_mode && has_approval_secret
}

pub fn cleanup_helper_after_exit(path: PathBuf) {
    std::thread::spawn(move || {
        for _ in 0..120 {
            match fs::remove_file(&path) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => std::thread::sleep(Duration::from_secs(1)),
            }
        }
    });
}

pub fn run_helper_requested() -> bool {
    env::args_os().nth(1).is_some_and(|arg| arg == HELPER_ARG)
}

pub async fn run_helper() -> Result<(), Box<dyn std::error::Error>> {
    let target =
        PathBuf::from(env::var_os("TRUSSIUM_UPDATE_TARGET").ok_or("update target missing")?);
    let staged =
        PathBuf::from(env::var_os("TRUSSIUM_UPDATE_STAGED").ok_or("staged update missing")?);
    let parent = env::var("TRUSSIUM_UPDATE_PARENT_PID")?.parse::<u32>()?;
    let cwd = PathBuf::from(
        env::var_os("TRUSSIUM_UPDATE_CWD").ok_or("update working directory missing")?,
    );
    let args: Vec<String> =
        serde_json::from_slice(&STANDARD.decode(env::var("TRUSSIUM_UPDATE_ARGS")?)?)?;
    let helper_path = PathBuf::from(
        env::var_os("TRUSSIUM_UPDATE_HELPER_PATH").ok_or("update helper path missing")?,
    );
    let backup = target.with_extension(format!("trussium-backup-{}", std::process::id()));
    let failed = target.with_extension(format!("trussium-failed-{}", std::process::id()));
    let port = env::var("PORT").unwrap_or_else(|_| "8080".into());
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(2));
    if let Some(cert_path) = env::var_os("SANDBOX_TLS_CERTFILE") {
        let cert = reqwest::Certificate::from_pem(&fs::read(cert_path)?)?;
        builder = builder.add_root_certificate(cert);
    }
    let client = builder.build()?;
    let scheme = if env::var_os("SANDBOX_TLS_CERTFILE").is_some() {
        "https"
    } else {
        "http"
    };
    let health_host = env::var("SANDBOX_TLS_SERVER_NAME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "localhost".into());

    let mut processes = System::new();
    for _ in 0..300 {
        processes.refresh_processes(ProcessesToUpdate::All, true);
        if processes.process(Pid::from_u32(parent)).is_none() {
            break;
        }
        sleep(Duration::from_millis(200)).await;
    }
    processes.refresh_processes(ProcessesToUpdate::All, true);
    if processes.process(Pid::from_u32(parent)).is_some() {
        return Err("old Sandbox process did not stop; update left staged for retry".into());
    }

    if let Err(error) = fs::rename(&target, &backup) {
        let _ = spawn_server(&target, &cwd, &args, &helper_path);
        return Err(
            format!("cannot make update backup; previous Sandbox restarted ({error})").into(),
        );
    }
    if let Err(error) = fs::rename(&staged, &target) {
        let _ = fs::rename(&backup, &target);
        let _ = spawn_server(&target, &cwd, &args, &helper_path);
        return Err(format!("cannot activate staged update: {error}").into());
    }

    let mut healthy = false;
    let mut child = match spawn_server(&target, &cwd, &args, &helper_path) {
        Ok(child) => child,
        Err(error) => {
            let _ = fs::rename(&target, &failed);
            fs::rename(&backup, &target)?;
            let _ = spawn_server(&target, &cwd, &args, &helper_path)?;
            return Err(format!(
                "updated Sandbox could not start; previous binary restored ({error})"
            )
            .into());
        }
    };
    for _ in 0..30 {
        if let Ok(response) = client
            .get(format!("{scheme}://{health_host}:{port}/health/live"))
            .send()
            .await
        {
            if response.status().is_success() {
                healthy = true;
                break;
            }
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(_) => break,
        }
        sleep(Duration::from_secs(1)).await;
    }
    if healthy {
        let _ = fs::remove_file(backup);
        #[cfg(not(target_os = "windows"))]
        let _ = fs::remove_file(helper_path);
        return Ok(());
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::rename(&target, &failed);
    fs::rename(&backup, &target)?;
    let _ = spawn_server(&target, &cwd, &args, &helper_path)?;
    let _ = fs::remove_file(failed);
    Err("updated Sandbox did not become healthy; previous binary restored".into())
}

fn spawn_server(
    target: &Path,
    cwd: &Path,
    args: &[String],
    helper_path: &Path,
) -> std::io::Result<std::process::Child> {
    Command::new(target)
        .args(args)
        .current_dir(cwd)
        .env_remove("TRUSSIUM_UPDATE_TARGET")
        .env_remove("TRUSSIUM_UPDATE_STAGED")
        .env_remove("TRUSSIUM_UPDATE_PARENT_PID")
        .env_remove("TRUSSIUM_UPDATE_CWD")
        .env_remove("TRUSSIUM_UPDATE_ARGS")
        .env("TRUSSIUM_UPDATE_HELPER_CLEANUP", helper_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

pub async fn stage_and_schedule(version: &str) -> Result<Value, String> {
    if !enabled() {
        return Err("self update is disabled; set SANDBOX_ENABLE_SELF_UPDATE=true and allow update_sandbox in SANDBOX_ALLOWED_TOOLS".into());
    }
    if externally_supervised() {
        return Err("self update is not available under systemd or launchd yet; use the service manager's controlled release update so it owns restart and rollback".into());
    }
    let target = env::current_exe().map_err(|e| format!("cannot locate running Sandbox: {e}"))?;
    let asset = platform_asset()?;
    let client = reqwest::Client::builder()
        .user_agent("trussium-mcp-sandbox-updater")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(display)?;
    let version = if version == "latest" {
        let release: Value = client
            .get(format!(
                "https://api.github.com/repos/{REPOSITORY}/releases/latest"
            ))
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2026-03-10")
            .send()
            .await
            .map_err(display)?
            .error_for_status()
            .map_err(display)?
            .json()
            .await
            .map_err(display)?;
        release
            .get("tag_name")
            .and_then(Value::as_str)
            .ok_or("GitHub latest release response has no tag_name")?
            .to_owned()
    } else {
        version.to_owned()
    };
    validate_tag(&version)?;
    let stem = format!("trussium-mcp-sandbox-{version}-{asset}");
    let base = format!("https://github.com/{REPOSITORY}/releases/download/{version}/{stem}");
    let archive_ext = if cfg!(target_os = "windows") {
        "zip"
    } else {
        "tar.gz"
    };
    let archive = download(&client, &format!("{base}.{archive_ext}")).await?;
    let checksum = download(&client, &format!("{base}.sha256")).await?;
    let digest = format!("{:x}", Sha256::digest(&archive));
    let expected = std::str::from_utf8(&checksum).map_err(display)?.trim();
    if expected != digest {
        return Err("release archive checksum mismatch".into());
    }
    verify_attestation(
        &client,
        &archive,
        &digest,
        &format!("{base}.sigstore.jsonl"),
        &version,
    )
    .await?;

    let binary = extract_binary(&archive, archive_ext)?;
    if binary.len() as u64 > MAX_BINARY_BYTES {
        return Err("release binary is larger than the supported limit".into());
    }
    let parent = target
        .parent()
        .ok_or("running binary has no parent directory")?;
    let staged = parent.join(format!(".trussium-update-{}", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o700);
    }
    let mut file = options
        .open(&staged)
        .map_err(|e| format!("cannot stage update beside the installed binary: {e}"))?;
    if let Err(error) = file.write_all(&binary).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(&staged);
        return Err(format!("cannot write staged update: {error}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).map_err(display)?;
    }
    schedule_helper(&target, &staged).map_err(|e| {
        let _ = fs::remove_file(&staged);
        format!("cannot schedule update activation: {e}")
    })?;
    Ok(
        serde_json::json!({"status":"verified_and_staged","version":version,"node_id":env::var("SANDBOX_NODE_ID").unwrap_or_default(),"message":"The verified update is staged. This node will briefly disconnect while it restarts, then return under the same node ID."}),
    )
}

fn externally_supervised() -> bool {
    [
        "INVOCATION_ID",
        "SYSTEMD_EXEC_PID",
        "LAUNCH_JOB_LABEL",
        "LAUNCH_JOBKEY_LABEL",
    ]
    .iter()
    .any(|key| env::var_os(key).is_some())
}

fn schedule_helper(target: &Path, staged: &Path) -> std::io::Result<()> {
    let exe = env::current_exe()?;
    let helper_path = target.with_extension(format!(
        "trussium-update-helper-{}{}",
        std::process::id(),
        if cfg!(target_os = "windows") {
            ".exe"
        } else {
            ""
        }
    ));
    fs::copy(&exe, &helper_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&helper_path, fs::Permissions::from_mode(0o700))?;
    }
    let args: Vec<String> = env::args().skip(1).collect();
    let args = STANDARD.encode(serde_json::to_vec(&args).map_err(std::io::Error::other)?);
    let cwd = env::current_dir()?;
    let result = Command::new(&helper_path)
        .arg(HELPER_ARG)
        .env("TRUSSIUM_UPDATE_TARGET", target)
        .env("TRUSSIUM_UPDATE_STAGED", staged)
        .env("TRUSSIUM_UPDATE_PARENT_PID", std::process::id().to_string())
        .env("TRUSSIUM_UPDATE_CWD", cwd)
        .env("TRUSSIUM_UPDATE_ARGS", args)
        .env("TRUSSIUM_UPDATE_HELPER_PATH", &helper_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(error) = result {
        let _ = fs::remove_file(helper_path);
        return Err(error);
    }
    tokio::spawn(async {
        sleep(Duration::from_millis(1500)).await;
        restart_signal().notify_one();
    });
    Ok(())
}

fn validate_tag(tag: &str) -> Result<(), String> {
    if tag.len() < 2
        || tag.len() > 64
        || !tag.starts_with('v')
        || !tag[1..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return Err("version must be a release tag such as v0.49.0".into());
    }
    Ok(())
}

fn platform_asset() -> Result<&'static str, String> {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", _) => Ok("macos-universal"),
        ("windows", "x86_64") => Ok("windows-x86_64"),
        ("linux", "x86_64") => Ok("linux-x86_64"),
        _ => Err(format!(
            "no published Sandbox release for {} {}",
            env::consts::OS,
            env::consts::ARCH
        )),
    }
}

async fn download(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(display)?
        .error_for_status()
        .map_err(display)?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_DOWNLOAD_BYTES as u64)
    {
        return Err("release asset exceeds the download size limit".into());
    }
    read_limited(response, MAX_DOWNLOAD_BYTES).await
}

async fn read_limited(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err("release response exceeds the size limit".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(display)? {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err("release response exceeds the size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn verify_attestation(
    client: &reqwest::Client,
    artifact: &[u8],
    digest: &str,
    sidecar_url: &str,
    version: &str,
) -> Result<(), String> {
    let sidecar = client
        .get(sidecar_url)
        .send()
        .await
        .ok()
        .filter(|response| response.status().is_success());
    let bundle_lines: Vec<String> = if let Some(response) = sidecar {
        let body = read_limited(response, MAX_BUNDLE_BYTES).await?;
        std::str::from_utf8(&body)
            .map_err(display)?
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(str::to_string)
            .collect()
    } else {
        github_api_bundles(client, digest).await?
    };
    let root = TrustedRoot::production().await.map_err(display)?;
    let verifier = Verifier::new(&root).map_err(display)?;
    let identity =
        format!("https://github.com/{REPOSITORY}/.github/workflows/release.yml@refs/heads/main");
    let policy = VerificationPolicy::new(identity, "https://token.actions.githubusercontent.com");
    for line in bundle_lines {
        let Ok(bundle) = Bundle::from_json(&line) else {
            continue;
        };
        if verifier.verify(artifact, &bundle, &policy).is_err() {
            continue;
        }
        if let SignatureContent::DsseEnvelope(envelope) = &bundle.content {
            let Ok(statement) = serde_json::from_slice::<Value>(envelope.payload.as_bytes()) else {
                continue;
            };
            if trusted_statement(&statement, version) {
                return Ok(());
            }
        }
    }
    Err("no valid GitHub Actions provenance attestation for this Trussium release archive".into())
}

fn trusted_statement(statement: &Value, version: &str) -> bool {
    statement.get("predicateType").and_then(Value::as_str) == Some("https://slsa.dev/provenance/v1")
        && statement
            .pointer("/predicate/buildDefinition/externalParameters/workflow/path")
            .and_then(Value::as_str)
            == Some(".github/workflows/release.yml")
        && statement
            .pointer("/predicate/buildDefinition/externalParameters/workflow/repository")
            .and_then(Value::as_str)
            == Some(&format!("https://github.com/{REPOSITORY}"))
        && statement
            .pointer("/predicate/buildDefinition/externalParameters/workflow/ref")
            .and_then(Value::as_str)
            == Some("refs/heads/main")
        && validate_tag(version).is_ok()
}

async fn github_api_bundles(client: &reqwest::Client, digest: &str) -> Result<Vec<String>, String> {
    let url = format!(
        "https://api.github.com/repos/{REPOSITORY}/attestations/sha256:{digest}?predicate_type=provenance&per_page=10"
    );
    let response = client
        .get(url)
        .header("accept", "application/vnd.github+json")
        .header("x-github-api-version", "2026-03-10")
        .send()
        .await
        .map_err(display)?
        .error_for_status()
        .map_err(display)?;
    let response: Value = serde_json::from_slice(&read_limited(response, MAX_BUNDLE_BYTES).await?)
        .map_err(display)?;
    let attestations = response
        .get("attestations")
        .and_then(Value::as_array)
        .ok_or("GitHub returned no artifact attestations")?;
    let mut bundles = Vec::new();
    for attestation in attestations {
        let Some(url) = attestation.get("bundle_url").and_then(Value::as_str) else {
            continue;
        };
        let Ok(response) = client.get(url).send().await else {
            continue;
        };
        let Ok(response) = response.error_for_status() else {
            continue;
        };
        let Ok(body) = read_limited(response, MAX_BUNDLE_BYTES).await else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&body) else {
            continue;
        };
        let value = value.get("bundle").unwrap_or(&value);
        if let Ok(json) = serde_json::to_string(value) {
            bundles.push(json);
        }
    }
    if bundles.is_empty() {
        return Err("GitHub has no retrievable provenance bundle for this release archive".into());
    }
    Ok(bundles)
}

fn extract_binary(archive: &[u8], extension: &str) -> Result<Vec<u8>, String> {
    let mut found = None;
    if extension == "zip" {
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(display)?;
        if zip.len() != 1 {
            return Err("release zip must contain exactly one file".into());
        }
        let mut entry = zip.by_index(0).map_err(display)?;
        if entry.name() != "trussium-mcp-sandbox-rs.exe"
            || entry.is_dir()
            || entry.size() > MAX_BINARY_BYTES
        {
            return Err("unexpected file in release zip".into());
        }
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut bytes).map_err(display)?;
        found = Some(bytes);
    } else {
        let mut tar = tar::Archive::new(GzDecoder::new(Cursor::new(archive)));
        let entries = tar.entries().map_err(display)?;
        for entry in entries {
            let mut entry = entry.map_err(display)?;
            let path = entry.path().map_err(display)?;
            if path != Path::new("trussium-mcp-sandbox-rs")
                || !entry.header().entry_type().is_file()
                || found.is_some()
                || entry.size() > MAX_BINARY_BYTES
            {
                return Err("unexpected entry in release archive".into());
            }
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut bytes).map_err(display)?;
            found = Some(bytes);
        }
    }
    found.ok_or_else(|| "release archive did not contain the Sandbox executable".into())
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    #[test]
    fn release_tag_is_strict_and_not_a_url() {
        assert!(validate_tag("v0.49.0").is_ok());
        assert!(validate_tag("v0.49.0-rc.1").is_ok());
        assert!(validate_tag("latest").is_err());
        assert!(validate_tag("../latest").is_err());
        assert!(validate_tag("https://example.com").is_err());
    }

    #[test]
    fn provenance_policy_requires_exact_repo_workflow_ref_and_predicate() {
        let statement = serde_json::json!({
            "predicateType":"https://slsa.dev/provenance/v1",
            "predicate":{"buildDefinition":{"externalParameters":{"workflow":{
                "repository":"https://github.com/trussiumhq/trussium-mcp-sandbox",
                "path":".github/workflows/release.yml",
                "ref":"refs/heads/main"
            }}}}
        });
        assert!(trusted_statement(&statement, "v1.2.3"));
        let mut forged = statement.clone();
        forged["predicate"]["buildDefinition"]["externalParameters"]["workflow"]["repository"] =
            Value::String("https://github.com/attacker/repo".into());
        assert!(!trusted_statement(&forged, "v1.2.3"));
        let mut wrong_workflow = statement.clone();
        wrong_workflow["predicate"]["buildDefinition"]["externalParameters"]["workflow"]["path"] =
            Value::String(".github/workflows/other.yml".into());
        assert!(!trusted_statement(&wrong_workflow, "v1.2.3"));
        assert!(!trusted_statement(&statement, "../../latest"));
    }

    #[test]
    fn platform_mapping_uses_only_published_asset_names() {
        assert!(matches!(
            platform_asset(),
            Ok("macos-universal" | "linux-x86_64" | "windows-x86_64")
        ));
    }

    #[test]
    fn tool_is_not_available_without_fleet_identity_and_approval_secret() {
        assert!(!available(false, true));
        assert!(!available(true, false));
    }

    #[test]
    fn archive_extraction_rejects_wrong_or_multiple_files() {
        let mut bytes = Vec::new();
        let mut tar = tar::Builder::new(GzEncoder::new(&mut bytes, Compression::default()));
        let data = b"test binary";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, "unexpected", &data[..])
            .unwrap();
        tar.finish().unwrap();
        drop(tar);
        assert!(extract_binary(&bytes, "tar.gz").is_err());
    }

    #[test]
    fn archive_extraction_accepts_only_the_expected_single_binary() {
        let mut bytes = Vec::new();
        let mut tar = tar::Builder::new(GzEncoder::new(&mut bytes, Compression::default()));
        let data = b"test binary";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, "trussium-mcp-sandbox-rs", &data[..])
            .unwrap();
        tar.finish().unwrap();
        drop(tar);
        assert_eq!(extract_binary(&bytes, "tar.gz").unwrap(), data);
    }
}
