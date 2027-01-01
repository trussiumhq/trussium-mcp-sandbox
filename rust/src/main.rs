use std::{
    collections::BTreeSet,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use ambient_authority::ambient_authority;
use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cap_std::fs::{Dir, OpenOptions as CapOpenOptions};
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use sysinfo::{DiskRefreshKind, Disks, System};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::Mutex as AsyncMutex,
    sync::RwLock as AsyncRwLock,
    time::{Duration, interval, timeout},
};

#[cfg(feature = "browser")]
mod browser;
#[cfg(feature = "desktop")]
mod desktop;
mod discovery;
mod pairing;
mod review;
mod self_update;
mod updater;

const MAX_REQUEST_BYTES: usize = 1_048_576;
const MAX_FILE_BYTES: usize = 1_048_576;
const MAX_UPDATE_MANIFEST_BYTES: usize = 16_384;
const MAX_UPDATE_ARTIFACT_BYTES: u64 = 1_073_741_824;
const MAX_OUTPUT_BYTES: usize = 32_768;
const MAX_SEARCH_MATCHES: usize = 100;
const MAX_APPROVAL_TTL: u64 = 60;
const DEFAULT_NODE_TOOLS: &[&str] = &["get_workspace_info", "read_file", "search_files"];
#[cfg(feature = "desktop")]
const DESKTOP_TOOL_NAMES: &[&str] = &[
    "desktop_screenshot",
    "desktop_click",
    "desktop_type",
    "desktop_hotkey",
    "desktop_scroll",
    "app_list_windows",
    "app_focus",
];

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
struct AppState {
    root_path: PathBuf,
    workspace: Arc<Dir>,
    token: Option<String>,
    review_token: Option<String>,
    platform_auth: bool,
    node_id: String,
    approval_secret: Option<String>,
    pairing: Option<Arc<pairing::PairingService>>,
    tls_enabled: bool,
    approval_state_path: PathBuf,
    allowed_tools: Option<BTreeSet<String>>,
    fleet_mode: bool,
    node_info_requests: Arc<AtomicU64>,
    update_dir: PathBuf,
    update_public_key: Option<Vec<u8>>,
    update_lock: Arc<AsyncMutex<()>>,
    update_gate: Arc<AsyncRwLock<()>>,
    update_pending: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(feature = "browser")]
    browser: Arc<browser::BrowserSession>,
    #[cfg(feature = "browser")]
    browser_available: bool,
    #[cfg(feature = "desktop")]
    desktop: Arc<desktop::DesktopSession>,
    #[cfg(feature = "desktop")]
    desktop_enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct McpRequest {
    jsonrpc: String,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default = "empty_params")]
    params: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateUpdateRequest {
    update_id: String,
    manifest: String,
}

fn empty_params() -> Value {
    json!({})
}

async fn load_tls_config(
    cert_file: Option<&Path>,
    key_file: Option<&Path>,
) -> Result<Option<axum_server::tls_rustls::RustlsConfig>, Box<dyn std::error::Error>> {
    match (cert_file, key_file) {
        (Some(cert), Some(key)) => {
            let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
            Ok(Some(config))
        }
        (None, None) => Ok(None),
        _ => Err("Set both SANDBOX_TLS_CERTFILE and SANDBOX_TLS_KEYFILE for HTTPS".into()),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if self_update::run_helper_requested() {
        self_update::run_helper().await?;
        return Ok(());
    }
    if let Some(helper) = env::var_os("TRUSSIUM_UPDATE_HELPER_CLEANUP") {
        self_update::cleanup_helper_after_exit(PathBuf::from(helper));
    }
    let args: Vec<String> = env::args().skip(1).collect();
    if args.as_slice() == ["pair-code"] {
        let code = pairing::issue_local_code(&pairing::default_state_path())?;
        println!("One-time Sandbox pairing code (expires in 5 minutes): {code}");
        println!("Enter it only in Harness Settings → Fleet over verified HTTPS.");
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "verify-update") && args.len() == 3 {
        let envelope = fs::read(&args[1])?;
        let verified = updater::verify_configured_update_file(
            &envelope,
            build_version(),
            update_target(),
            Path::new(&args[2]),
        )?;
        println!(
            "Verified signed update {} for {}",
            verified.manifest().version,
            update_target()
        );
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "verify-install") && args.len() == 3 {
        let envelope = fs::read(&args[1])?;
        let verified = updater::verify_install_file(
            &envelope,
            &updater::configured_public_key()?,
            update_target(),
            Path::new(&args[2]),
        )?;
        println!(
            "Verified signed release {} for {}",
            verified.manifest().version,
            update_target()
        );
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "apply-update") && args.len() == 4 {
        let target = PathBuf::from(&args[1]);
        validate_update_target_path(&target)?;
        let envelope = fs::read(&args[2])?;
        let artifact = read_update_artifact(Path::new(&args[3]))?;
        let verified = updater::verify_configured_update(
            &envelope,
            build_version(),
            update_target(),
            &artifact,
        )?;
        let (stage, backup) = update_paths(&target);
        updater::stage_verified_artifact(&target, &stage, &artifact, &verified)?;
        updater::activate_staged_update(&target, &stage, &backup)?;
        println!(
            "Activated signed update {}. Service restart and health check are required; backup retained at {}",
            verified.manifest().version,
            backup.display()
        );
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "rollback-update") && args.len() == 2 {
        let target = PathBuf::from(&args[1]);
        validate_update_target_path(&target)?;
        let (_, backup) = update_paths(&target);
        updater::rollback_update(&target, &backup)?;
        println!("Previous Sandbox binary restored from signed-update backup.");
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "finalize-update") && args.len() == 2 {
        let target = PathBuf::from(&args[1]);
        validate_update_target_path(&target)?;
        let (_, backup) = update_paths(&target);
        updater::finalize_update(&backup)?;
        println!("Signed-update rollback backup removed after health confirmation.");
        return Ok(());
    }
    if args.as_slice() == ["stdio"] {
        let state = build_app_state(false).await?;
        return run_stdio_loop(&state).await;
    }
    if !args.is_empty() {
        return Err("Usage: trussium-mcp-sandbox-rs [stdio|pair-code|verify-update MANIFEST ARTIFACT|verify-install MANIFEST ARTIFACT|apply-update TARGET MANIFEST ARTIFACT|rollback-update TARGET|finalize-update TARGET]".into());
    }
    let tls_cert = env::var_os("SANDBOX_TLS_CERTFILE")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let tls_key = env::var_os("SANDBOX_TLS_KEYFILE")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let tls_config = load_tls_config(tls_cert.as_deref(), tls_key.as_deref()).await?;
    let discovery_scheme = if tls_config.is_some() {
        "https"
    } else {
        "http"
    };
    let state = build_app_state(tls_config.is_some()).await?;
    #[cfg(feature = "browser")]
    let browser_session = state.browser.clone();
    let mut discovery_capabilities = vec!["mcp"];
    discovery_capabilities.extend(node_capabilities(&state));
    let app = router(state);
    let host = env::var("HOST").unwrap_or_else(|_| "0.0.0.0".into());
    let port = env::var("PORT").unwrap_or_else(|_| "8080".into());
    let port_number = port.parse::<u16>()?;
    let mut advertiser = match discovery::LanAdvertiser::from_env(
        port_number,
        &discovery_capabilities,
        discovery_scheme,
    ) {
        Ok(Some(mut advertiser)) => {
            match advertiser.start() {
                Ok(()) => eprintln!(
                    "LAN discovery registration submitted for {}; visibility depends on local multicast reachability",
                    discovery::SERVICE_TYPE
                ),
                Err(error) => {
                    eprintln!("LAN discovery unavailable ({error}); continuing without discovery");
                }
            }
            // Keep the configured advertiser alive so the periodic refresh
            // can retry registration after multicast or address recovery.
            Some(advertiser)
        }
        Ok(None) => {
            let setting = env::var("SANDBOX_MDNS_ENABLED")
                .or_else(|_| env::var("SANDBOX_DISCOVERY_ENABLED"))
                .ok();
            let has_node_id =
                env::var("SANDBOX_NODE_ID").is_ok_and(|value| !value.trim().is_empty());
            if let Ok(Some(reason)) =
                discovery::discovery_disabled_reason(setting.as_deref(), has_node_id)
            {
                eprintln!(
                    "LAN discovery disabled ({reason}); set SANDBOX_MDNS_ENABLED=true with a stable SANDBOX_NODE_ID and node bearer token to advertise this node"
                );
            }
            None
        }
        Err(error) => {
            eprintln!(
                "LAN discovery configuration invalid ({error}); continuing without discovery"
            );
            None
        }
    };

    let (shutdown_discovery, mut discovery_shutdown) = tokio::sync::oneshot::channel();
    let discovery_task = advertiser.take().map(|mut advertiser| {
        tokio::spawn(async move {
            let mut refresh = interval(Duration::from_secs(30));
            loop {
                tokio::select! {
                    _ = refresh.tick() => {
                        if let Err(error) = advertiser.refresh() {
                            eprintln!("LAN discovery refresh failed ({error})");
                        }
                    }
                    _ = &mut discovery_shutdown => {
                        advertiser.close();
                        break;
                    }
                }
            }
        })
    });

    let serve_result = if let Some(tls_config) = tls_config {
        let addr: std::net::SocketAddr = tokio::net::lookup_host((host.as_str(), port_number))
            .await?
            .next()
            .ok_or("failed to resolve bind address")?;
        let handle = axum_server::Handle::new();
        let shutdown_handle = handle.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = self_update::restart_signal().notified() => {},
            }
            shutdown_handle.graceful_shutdown(Some(Duration::from_secs(10)));
        });
        axum_server::bind_rustls(addr, tls_config)
            .handle(handle)
            .serve(app.into_make_service())
            .await
    } else {
        let listener = tokio::net::TcpListener::bind(format!("{host}:{port}")).await?;
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {},
                    _ = self_update::restart_signal().notified() => {},
                }
            })
            .await
    };
    let _ = shutdown_discovery.send(());
    if let Some(task) = discovery_task {
        let _ = task.await;
    }
    #[cfg(feature = "browser")]
    browser_session.close().await;
    serve_result?;
    Ok(())
}

async fn build_app_state(tls_enabled: bool) -> Result<AppState, Box<dyn std::error::Error>> {
    let root = env::var_os("WORKSPACE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let root = fs::canonicalize(root)?;
    let workspace = Dir::open_ambient_dir(&root, ambient_authority())?;
    let node_id = env::var("SANDBOX_NODE_ID").unwrap_or_else(|_| hostname());
    let token = env::var("SANDBOX_NODE_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| env::var("MCP_SANDBOX_TOKEN").ok().filter(|s| !s.is_empty()));
    let review_token = env::var("SANDBOX_REVIEW_TOKEN")
        .ok()
        .filter(|value| value.len() >= 32);
    let fleet_mode = env::var_os("SANDBOX_NODE_ID").is_some();
    let allowed_tools = configured_tools(fleet_mode);
    let approval_state_path = env::var_os("SANDBOX_APPROVAL_STATE_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local/share/trussium-mcp-sandbox/approval-nonces.sqlite3")
        });
    let approval_secret = env::var("SANDBOX_FLEET_APPROVAL_SECRET")
        .ok()
        .filter(|s| !s.is_empty());
    let pairing_service = if tls_enabled {
        token
            .clone()
            .zip(approval_secret.clone())
            .and_then(|(node_token, approval)| {
                pairing::PairingService::new(
                    pairing::default_state_path(),
                    node_id.clone(),
                    node_token,
                    approval,
                )
            })
            .map(Arc::new)
    } else {
        None
    };
    if let (true, Some(secret)) = (fleet_mode, approval_secret.as_deref()) {
        if secret.len() < 32 {
            return Err("fleet approval secret must be at least 32 bytes".into());
        }
        initialize_approval_store(&approval_state_path)?;
    }
    #[cfg(feature = "browser")]
    let browser_session = Arc::new(browser::BrowserSession::default());
    #[cfg(feature = "browser")]
    let browser_available = match browser_session.initialize().await {
        Ok(()) => true,
        Err(error) => {
            eprintln!("browser capability unavailable ({error}); continuing without browser tools");
            false
        }
    };
    #[cfg(feature = "desktop")]
    let desktop_session = Arc::new(desktop::DesktopSession::default());
    #[cfg(feature = "desktop")]
    let desktop_enabled = desktop_env_enabled();
    Ok(AppState {
        root_path: root,
        workspace: Arc::new(workspace),
        token,
        review_token,
        platform_auth: env_bool("CLOUD_RUN_IAM_AUTH"),
        node_id,
        approval_secret,
        pairing: pairing_service,
        tls_enabled,
        approval_state_path,
        allowed_tools,
        fleet_mode,
        node_info_requests: Arc::new(AtomicU64::new(0)),
        update_dir: update_root(),
        update_public_key: updater::configured_public_key().ok(),
        update_lock: Arc::new(AsyncMutex::new(())),
        update_gate: Arc::new(AsyncRwLock::new(())),
        update_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        #[cfg(feature = "browser")]
        browser: browser_session,
        #[cfg(feature = "browser")]
        browser_available,
        #[cfg(feature = "desktop")]
        desktop: desktop_session,
        #[cfg(feature = "desktop")]
        desktop_enabled,
    })
}

async fn run_stdio_loop(state: &AppState) -> Result<(), Box<dyn std::error::Error>> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_stdio_line(state, &line).await {
            stdout.write_all(&reply).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }
    #[cfg(feature = "browser")]
    state.browser.close().await;
    Ok(())
}

async fn handle_stdio_line(state: &AppState, line: &str) -> Option<Vec<u8>> {
    let headers = HeaderMap::new();
    let response = process_mcp_bytes(state, &headers, line.as_bytes()).await;
    if response.status() == StatusCode::ACCEPTED {
        return None;
    }
    let bytes = to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .ok()?;
    if bytes.is_empty() {
        None
    } else {
        Some(bytes.to_vec())
    }
}

fn normalize_build_version(raw: Option<&'static str>) -> &'static str {
    raw.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.trim_start_matches('v'))
        .filter(|v| !v.is_empty())
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

fn build_version() -> &'static str {
    normalize_build_version(option_env!("TRUSSIUM_BUILD_VERSION"))
}

fn update_target() -> &'static str {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "x86_64") => "macos-x86_64",
        ("macos", "aarch64") => "macos-arm64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-arm64",
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-arm64",
        _ => "unsupported-platform",
    }
}

fn read_update_artifact(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    const MAX_LOCAL_UPDATE_BYTES: u64 = 1024 * 1024 * 1024;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file()
        || metadata.len() == 0
        || metadata.len() > MAX_LOCAL_UPDATE_BYTES
    {
        return Err("update artifact must be a non-empty regular file under 1 GiB".into());
    }
    Ok(fs::read(path)?)
}

fn validate_update_target_path(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let expected = if cfg!(windows) {
        "trussium-mcp-sandbox-rs.exe"
    } else {
        "trussium-mcp-sandbox-rs"
    };
    if name != expected {
        return Err(format!("update target filename must be {expected}").into());
    }
    Ok(())
}

fn update_paths(target: &Path) -> (PathBuf, PathBuf) {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    (
        parent.join(format!(".{name}.next")),
        parent.join(format!(".{name}.backup")),
    )
}

fn router(state: AppState) -> Router {
    let router = Router::new()
        .route("/health/live", get(health_live))
        .route("/node/info", get(node_info))
        .route("/v1/updates/status", get(update_status))
        .route("/v1/updates", post(update_create))
        .route(
            "/v1/updates/{update_id}",
            get(update_get).delete(update_cancel),
        )
        .route(
            "/v1/updates/{update_id}/artifact",
            put(update_upload_artifact),
        )
        .route("/v1/updates/{update_id}/activate", post(update_activate))
        .route("/metrics", get(metrics))
        .route("/v1/pair/claim", post(pair_claim))
        .route("/v1/mcp", post(mcp))
        .route("/v1/workspace/review", get(review::workspace_review));
    #[cfg(feature = "browser")]
    let router = router.route("/v1/browser/stream", get(browser_stream));
    router.with_state(state)
}

async fn pair_claim(
    State(state): State<AppState>,
    Json(request): Json<pairing::PairClaimRequest>,
) -> Response {
    if !state.tls_enabled {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Pairing requires verified HTTPS on this Sandbox"})),
        )
            .into_response();
    }
    let Some(service) = state.pairing.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Pairing is not configured on this Sandbox"})),
        )
            .into_response();
    };
    let mut response = match service.claim(request) {
        Ok(credentials) => (StatusCode::OK, Json(credentials)).into_response(),
        Err(pairing::PairClaimError::WrongNode | pairing::PairClaimError::InvalidOrExpired) => (
            StatusCode::GONE,
            Json(json!({"detail":"pairing_code_invalid_or_expired"})),
        )
            .into_response(),
        Err(pairing::PairClaimError::Unavailable) => (
            StatusCode::GONE,
            Json(json!({"detail":"pairing_code_invalid_or_expired"})),
        )
            .into_response(),
        Err(pairing::PairClaimError::Storage) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail":"pairing_state_unavailable"})),
        )
            .into_response(),
    };
    // Pairing returns permanent node credentials exactly once. Prevent clients
    // and intermediate proxies from retaining a response in a shared cache.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store, no-cache, max-age=0"),
    );
    response
}

#[cfg(feature = "browser")]
async fn browser_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    if !authorized(&headers, state.token.as_deref(), state.platform_auth) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    if !state.browser_available {
        return (StatusCode::SERVICE_UNAVAILABLE, "browser unavailable").into_response();
    }
    upgrade
        .on_upgrade(move |mut socket| async move {
            use axum::extract::ws::Message;
            let mut frames = interval(Duration::from_millis(500));
            loop {
                tokio::select! {
                    _ = frames.tick() => {
                        let frame = match state.browser.screenshot(false, None).await {
                            Ok(frame) => frame,
                            Err(error) => json!({"error": error}),
                        };
                        let Ok(payload) = serde_json::to_string(&frame) else { break; };
                        if !matches!(timeout(Duration::from_secs(2), socket.send(Message::Text(payload.into()))).await, Ok(Ok(()))) {
                            break;
                        }
                    }
                    message = socket.recv() => {
                        match message {
                            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                            _ => {}
                        }
                    }
                }
            }
        })
        .into_response()
}

async fn health_live() -> Json<Value> {
    Json(json!({"status":"ok"}))
}

/// Authenticated worker-update capability/status surface. Harness-driven
/// activation is advertised only when the platform's supervised updater
/// helper is installed beside the worker binary.
async fn update_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !authorized(&headers, state.token.as_deref(), state.platform_auth) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    let root = state.update_dir.clone();
    let status = state_read(&root);
    let update = if current_update_id(&root).is_empty() {
        None
    } else {
        Some(
            json!({"id":current_update_id(&root),"state":status,"progress":if root.join("artifact.bin").exists(){100}else{0}}),
        )
    };
    let helper_name = if cfg!(windows) {
        "run-update-job.ps1"
    } else {
        "run-update-job.sh"
    };
    let helper_available = root
        .parent()
        .is_some_and(|parent| parent.join(helper_name).is_file());
    Json(json!({
        "node_id": state.node_id,
        "version": build_version(),
        "target": update_target(),
        "policy": "manual",
        "state": if status.is_empty() { "idle" } else { status.as_str() },
        "update": update,
        "remote_activation": if helper_available { "available" } else { "unavailable" },
    }))
    .into_response()
}

fn update_root() -> PathBuf {
    if cfg!(windows) {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                env::var_os("USERPROFILE")
                    .map(PathBuf::from)
                    .unwrap_or_default()
            })
            .join("Trussium/McpSandbox/remote-update")
    } else {
        env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(".local/share/trussium-mcp-sandbox/remote-update")
    }
}

fn update_auth(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    if !state.tls_enabled {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Worker updates require verified HTTPS"})),
        )
            .into_response());
    }
    if !authorized(headers, state.token.as_deref(), state.platform_auth) {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail":"unauthorized"})),
        )
            .into_response());
    }
    if state
        .approval_secret
        .as_deref()
        .is_none_or(|s| s.len() < 32)
    {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Worker update approval secret is not configured"})),
        )
            .into_response());
    }
    Ok(())
}

fn valid_update_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn update_hmac_ok(
    state: &AppState,
    headers: &HeaderMap,
    id: &str,
    action: &str,
    payload_hash: &str,
) -> bool {
    let (Some(secret), Some(provided)) = (
        state.approval_secret.as_deref(),
        headers
            .get("x-trussium-update-approval")
            .and_then(|h| h.to_str().ok()),
    ) else {
        return false;
    };
    let message = format!(
        "trussium-update-v1\n{}\n{}\n{}\n{}",
        state.node_id, id, action, payload_hash
    );
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(message.as_bytes());
    let expected = format!("{:x}", mac.finalize().into_bytes());
    bool::from(expected.as_bytes().ct_eq(provided.as_bytes()))
}

fn digest_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}

fn state_path(root: &Path) -> PathBuf {
    root.join("state")
}
fn state_read(root: &Path) -> String {
    fs::read_to_string(state_path(root))
        .unwrap_or_default()
        .trim()
        .to_owned()
}
fn current_update_id(root: &Path) -> String {
    fs::read_to_string(root.join("update_id"))
        .unwrap_or_default()
        .trim()
        .to_owned()
}
fn state_write(root: &Path, state: &str) -> Result<(), String> {
    let path = state_path(root);
    let tmp = root.join("state.new");
    let _ = fs::remove_file(&tmp);
    write_private(&tmp, state.as_bytes())?;
    fs::rename(tmp, path).map_err(|e| e.to_string())
}

async fn update_create(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = update_auth(&state, &headers) {
        return r;
    }
    let _guard = state.update_lock.lock().await;
    if body.len() > MAX_UPDATE_MANIFEST_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({"detail":"Update manifest request too large"})),
        )
            .into_response();
    }
    let id = match serde_json::from_slice::<CreateUpdateRequest>(&body) {
        Ok(r) if valid_update_id(&r.update_id) => r.update_id,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"detail":"Invalid update request"})),
            )
                .into_response();
        }
    };
    if !update_hmac_ok(&state, &headers, &id, "create", &digest_hex(&body)) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail":"Invalid update approval"})),
        )
            .into_response();
    }
    let request: CreateUpdateRequest = serde_json::from_slice(&body).unwrap();
    let Ok(manifest) = URL_SAFE_NO_PAD.decode(request.manifest.as_bytes()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail":"Manifest encoding is invalid"})),
        )
            .into_response();
    };
    if manifest.is_empty() || manifest.len() > MAX_UPDATE_MANIFEST_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({"detail":"Signed manifest is empty or too large"})),
        )
            .into_response();
    }
    let root = state.update_dir.clone();
    let current = state_read(&root);
    if !current.is_empty() && !matches!(current.as_str(), "succeeded" | "failed" | "cancelled") {
        return (
            StatusCode::CONFLICT,
            Json(json!({"detail":"Another worker update is active"})),
        )
            .into_response();
    }
    if let Err(e) = fs::create_dir_all(&root) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail":e.to_string()})),
        )
            .into_response();
    }
    for name in ["manifest.json", "artifact.bin", "state", "update_id"] {
        let _ = fs::remove_file(root.join(name));
    }
    if let Err(e) = write_private(&root.join("manifest.json"), &manifest)
        .and_then(|_| write_private(&root.join("update_id"), id.as_bytes()))
        .and_then(|_| state_write(&root, "created"))
    {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail":e}))).into_response();
    }
    (
        StatusCode::ACCEPTED,
        Json(json!({"update_id":id,"state":"created"})),
    )
        .into_response()
}

async fn update_upload_artifact(
    State(state): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if let Err(r) = update_auth(&state, &headers) {
        return r;
    }
    let _guard = state.update_lock.lock().await;
    if !valid_update_id(&id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let root = state.update_dir.clone();
    if current_update_id(&root) != id || state_read(&root) != "created" {
        return (
            StatusCode::CONFLICT,
            Json(json!({"detail":"Update is not awaiting an artifact"})),
        )
            .into_response();
    }
    let path = root.join("artifact.bin");
    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(f) => f,
        Err(_) => return StatusCode::CONFLICT.into_response(),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            let _ = fs::remove_file(&path);
            return StatusCode::BAD_REQUEST.into_response();
        };
        size = size.saturating_add(chunk.len() as u64);
        if size > MAX_UPDATE_ARTIFACT_BYTES {
            let _ = fs::remove_file(&path);
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        hasher.update(&chunk);
        if file.write_all(&chunk).is_err() {
            let _ = fs::remove_file(&path);
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }
    if file.sync_all().is_err() {
        let _ = fs::remove_file(&path);
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let hash = format!("{:x}", hasher.finalize());
    if !update_hmac_ok(&state, &headers, &id, "artifact", &hash) {
        let _ = fs::remove_file(&path);
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let envelope = match fs::read(root.join("manifest.json")) {
        Ok(x) => x,
        Err(_) => return StatusCode::CONFLICT.into_response(),
    };
    let Some(public_key) = state.update_public_key.as_deref() else {
        let _ = fs::remove_file(&path);
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Worker update verification key is not configured"})),
        )
            .into_response();
    };
    if let Err(e) = updater::verify_update_file(
        &envelope,
        public_key,
        build_version(),
        update_target(),
        &path,
    ) {
        let _ = fs::remove_file(&path);
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail":e}))).into_response();
    }
    if let Err(e) = state_write(&root, "staged") {
        let _ = fs::remove_file(&path);
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail":e}))).into_response();
    }
    (
        StatusCode::OK,
        Json(json!({"update_id":id,"state":"staged","progress":100})),
    )
        .into_response()
}

async fn update_get(
    State(state): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = update_auth(&state, &headers) {
        return r;
    }
    let root = state.update_dir.clone();
    if !valid_update_id(&id)
        || current_update_id(&root) != id
        || !root.join("manifest.json").exists()
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let manifest = fs::read(root.join("manifest.json")).unwrap_or_default();
    let version = serde_json::from_slice::<updater::SignedUpdateManifest>(&manifest)
        .ok()
        .and_then(|env| serde_json::from_str::<updater::UpdateManifest>(&env.manifest).ok())
        .map(|m| m.version);
    Json(json!({"update_id":id,"version":version,"state":state_read(&root),"progress":if root.join("artifact.bin").exists(){100}else{0}})).into_response()
}

async fn update_cancel(
    State(state): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(r) = update_auth(&state, &headers) {
        return r;
    }
    let _guard = state.update_lock.lock().await;
    if !valid_update_id(&id)
        || current_update_id(&state.update_dir) != id
        || !body.is_empty()
        || !update_hmac_ok(&state, &headers, &id, "cancel", &digest_hex(&body))
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let root = state.update_dir.clone();
    if !matches!(state_read(&root).as_str(), "created" | "staged") {
        return (
            StatusCode::CONFLICT,
            Json(json!({"detail":"Activated updates cannot be cancelled"})),
        )
            .into_response();
    }
    let _ = fs::remove_file(root.join("manifest.json"));
    let _ = fs::remove_file(root.join("artifact.bin"));
    let _ = state_write(&root, "cancelled");
    StatusCode::NO_CONTENT.into_response()
}

async fn update_activate(
    State(state): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(r) = update_auth(&state, &headers) {
        return r;
    }
    let _guard = state.update_lock.lock().await;
    if !valid_update_id(&id)
        || current_update_id(&state.update_dir) != id
        || !body.is_empty()
        || !update_hmac_ok(&state, &headers, &id, "activate", &digest_hex(&body))
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // Wait for active MCP actions to finish before asking the service manager
    // to restart this worker. Keep the pending flag set after acceptance so a
    // new action cannot begin in the restart window.
    let _drain = state.update_gate.write().await;
    let root = state.update_dir.clone();
    if state_read(&root) != "staged" {
        return (
            StatusCode::CONFLICT,
            Json(json!({"detail":"A verified artifact is required before activation"})),
        )
            .into_response();
    }
    let (helper, trigger) = if cfg!(windows) {
        let base = state.update_dir.parent().unwrap_or_else(|| Path::new("."));
        (
            base.join("run-update-job.ps1"),
            (
                "schtasks",
                vec![
                    "/Run".to_owned(),
                    "/TN".to_owned(),
                    "Trussium MCP Sandbox Update".to_owned(),
                ],
            ),
        )
    } else {
        let base = state.update_dir.parent().unwrap_or_else(|| Path::new("."));
        let helper = base.join("run-update-job.sh");
        if cfg!(target_os = "macos") {
            // `UID` is not reliably exported into launchd jobs. The Sandbox
            // runs as the logged-in user, so resolve that user's numeric ID
            // from the process credentials rather than defaulting to gui/0.
            let uid = env::var("UID")
                .ok()
                .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
                .or_else(|| {
                    std::process::Command::new("id")
                        .arg("-u")
                        .output()
                        .ok()
                        .filter(|output| output.status.success())
                        .and_then(|output| String::from_utf8(output.stdout).ok())
                        .map(|value| value.trim().to_owned())
                        .filter(|value| {
                            !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
                        })
                });
            let Some(uid) = uid else {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"detail":"Could not resolve the logged-in macOS user for the update service"})),
                )
                    .into_response();
            };
            (
                helper,
                (
                    "launchctl",
                    vec![
                        "kickstart".into(),
                        format!("gui/{uid}/com.trussium.mcp-sandbox.updater"),
                    ],
                ),
            )
        } else {
            (
                helper,
                (
                    "systemctl",
                    vec![
                        "--user".into(),
                        "start".into(),
                        "trussium-mcp-sandbox-update.service".into(),
                    ],
                ),
            )
        }
    };
    if !helper.is_file() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Supervised update helper is not installed"})),
        )
            .into_response();
    }
    if let Err(e) = state_write(&root, "queued") {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail":e}))).into_response();
    }
    if !trigger_worker_update(&state, trigger.0, &trigger.1).await {
        let _ = state_write(&root, "staged");
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Could not start the supervised update helper"})),
        )
            .into_response();
    }
    (
        StatusCode::ACCEPTED,
        Json(json!({"update_id":id,"state":"queued"})),
    )
        .into_response()
}

async fn trigger_worker_update(state: &AppState, program: &str, args: &[String]) -> bool {
    state.update_pending.store(true, Ordering::Release);
    let result = Command::new(program).args(args).status().await;
    if matches!(result, Ok(status) if status.success()) {
        true
    } else {
        state.update_pending.store(false, Ordering::Release);
        false
    }
}

async fn node_info(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if state.fleet_mode && state.token.is_none() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"Fleet node authentication is not configured"})),
        )
            .into_response();
    }
    if state.token.is_some() && !authorized(&headers, state.token.as_deref(), state.platform_auth) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail":"Unauthorized node token"})),
        )
            .into_response();
    }
    state.node_info_requests.fetch_add(1, Ordering::Relaxed);
    let cpus = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    let mut system = System::new();
    system.refresh_memory();
    let load = System::load_average().one;
    let disk_free = disk_free_for(&state.root_path);
    let tags: Vec<String> = env::var("SANDBOX_NODE_TAGS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let hostname = configured_discovery_hostname();
    let allowed: Vec<String> = state
        .allowed_tools
        .as_ref()
        .map(|s| s.iter().cloned().collect())
        .unwrap_or_else(|| vec!["all".into()]);
    Json(json!({
        "node_id": state.node_id,
        "version": build_version(),
        "hostname": hostname,
        "os": python_os_name(),
        "arch": python_arch_name(),
        "cpu_count": cpus,
        "memory_total_bytes": system.total_memory(),
        "memory_used_bytes": system.used_memory(),
        "load_1m": (load * 1000.0).round() / 1000.0,
        "disk_free_bytes": disk_free,
        "gpu_name": detect_nvidia_gpu().await,
        "tags": tags,
        "policy": env::var("SANDBOX_NODE_POLICY").unwrap_or_else(|_| "ask-first".into()),
        "capabilities": node_capabilities(&state),
        "allowed_tools": allowed
    }))
    .into_response()
}

fn node_capabilities(state: &AppState) -> Vec<&'static str> {
    #[allow(unused_mut)]
    let mut capabilities = vec!["files"];
    #[cfg(feature = "browser")]
    if state.browser_available {
        capabilities.push("browser");
    }
    #[cfg(feature = "desktop")]
    if desktop_capability_enabled(state) {
        capabilities.push("desktop");
    }
    #[cfg(all(not(feature = "browser"), not(feature = "desktop")))]
    let _ = state;
    capabilities
}

async fn metrics(State(state): State<AppState>) -> Response {
    let node = prometheus_escape(&state.node_id);
    let load = System::load_average().one;
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let mut system = System::new();
    system.refresh_memory();
    let disk = disk_free_for(&state.root_path);
    let body = format!(
        "# HELP trussium_sandbox_up Sandbox node availability (1 = up).\n# TYPE trussium_sandbox_up gauge\ntrussium_sandbox_up{{node_id=\"{node}\"}} 1\n# HELP trussium_sandbox_cpu_count Logical CPU count.\n# TYPE trussium_sandbox_cpu_count gauge\ntrussium_sandbox_cpu_count{{node_id=\"{node}\"}} {cpus}\n# HELP trussium_sandbox_memory_total_bytes Total system memory bytes.\n# TYPE trussium_sandbox_memory_total_bytes gauge\ntrussium_sandbox_memory_total_bytes{{node_id=\"{node}\"}} {}\n# HELP trussium_sandbox_memory_used_bytes Used system memory bytes.\n# TYPE trussium_sandbox_memory_used_bytes gauge\ntrussium_sandbox_memory_used_bytes{{node_id=\"{node}\"}} {}\n# HELP trussium_sandbox_load_1m 1-minute system load average.\n# TYPE trussium_sandbox_load_1m gauge\ntrussium_sandbox_load_1m{{node_id=\"{node}\"}} {load:.4}\n# HELP trussium_sandbox_disk_free_bytes Free disk bytes in workspace root.\n# TYPE trussium_sandbox_disk_free_bytes gauge\ntrussium_sandbox_disk_free_bytes{{node_id=\"{node}\"}} {disk}\n# HELP trussium_sandbox_node_info_requests_total Total /node/info requests.\n# TYPE trussium_sandbox_node_info_requests_total counter\ntrussium_sandbox_node_info_requests_total{{node_id=\"{node}\"}} {}\n",
        system.total_memory(),
        system.used_memory(),
        state.node_info_requests.load(Ordering::Relaxed)
    );
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], body).into_response()
}

async fn mcp(State(state): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    if !authorized(&headers, state.token.as_deref(), state.platform_auth) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail":"unauthorized"})),
        )
            .into_response();
    }
    let body = match to_bytes(body, MAX_REQUEST_BYTES + 1).await {
        Ok(body) if body.len() <= MAX_REQUEST_BYTES => body,
        _ => {
            return rpc_error(
                Value::Null,
                -32600,
                "request too large",
                StatusCode::PAYLOAD_TOO_LARGE,
            );
        }
    };
    process_mcp_bytes(&state, &headers, &body).await
}

async fn process_mcp_bytes(state: &AppState, headers: &HeaderMap, body: &[u8]) -> Response {
    if body.len() > MAX_REQUEST_BYTES {
        return rpc_error(
            Value::Null,
            -32600,
            "request too large",
            StatusCode::PAYLOAD_TOO_LARGE,
        );
    }
    let request: McpRequest = match serde_json::from_slice::<McpRequest>(body) {
        Ok(value)
            if value.jsonrpc == "2.0"
                && value.id.as_ref().is_none_or(valid_request_id)
                && value.params.is_object()
                && !value.method.is_empty()
                && value.method.len() <= 64 =>
        {
            value
        }
        _ => {
            return rpc_error(
                Value::Null,
                -32600,
                "invalid JSON-RPC request",
                StatusCode::BAD_REQUEST,
            );
        }
    };
    let Some(id) = request.id else {
        return StatusCode::ACCEPTED.into_response();
    };
    match request.method.as_str() {
        "initialize" => {
            let client_version = request
                .params
                .get("protocolVersion")
                .and_then(Value::as_str);
            let protocol_version = match client_version {
                Some(version @ ("2025-06-18" | "2025-03-26" | "2024-11-05")) => version,
                _ => "2025-03-26",
            };
            rpc_result(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": "trussium-mcp-sandbox",
                        "version": build_version()
                    }
                }),
            )
        }
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(id, json!({"tools": tool_specs(state)})),
        "tools/call" => {
            let _operation = state.update_gate.read().await;
            if state.update_pending.load(Ordering::Acquire) {
                return rpc_error(
                    id,
                    -32004,
                    "worker update is restarting this node; new actions are temporarily unavailable",
                    StatusCode::OK,
                );
            }
            call_tool(state, headers, id, request.params).await
        }
        method => rpc_error(
            id,
            -32601,
            &format!("method not found: {method}"),
            StatusCode::OK,
        ),
    }
}

async fn call_tool(state: &AppState, headers: &HeaderMap, id: Value, params: Value) -> Response {
    let name = params.get("name").and_then(Value::as_str);
    let Some(name) = name else {
        return rpc_error(id, -32602, "unknown tool: null", StatusCode::OK);
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return rpc_error(id, -32602, "arguments must be an object", StatusCode::OK);
    }
    #[allow(unused_mut)]
    let mut known = Vec::from([
        "get_workspace_info",
        "read_file",
        "write_file",
        "edit_file",
        "search_files",
        "run_command",
    ]);
    #[cfg(feature = "browser")]
    if state.browser_available {
        known.extend([
            "browser_navigate",
            "browser_click",
            "browser_click_at",
            "browser_type",
            "browser_type_text",
            "browser_press_key",
            "browser_scroll",
            "browser_back",
            "browser_forward",
            "browser_screenshot",
        ]);
    }
    #[cfg(feature = "desktop")]
    if state.desktop_enabled {
        known.extend(DESKTOP_TOOL_NAMES.iter().copied());
    }
    if self_update::available(state.fleet_mode, state.approval_secret.is_some())
        && state
            .allowed_tools
            .as_ref()
            .is_none_or(|allowed| allowed.contains("update_sandbox"))
    {
        known.push("update_sandbox");
    }
    if !known.contains(&name) {
        return rpc_error(id, -32602, &format!("unknown tool: {name}"), StatusCode::OK);
    }
    if let Err(message) = validate_args(name, &args) {
        return rpc_error(id, -32602, &message, StatusCode::OK);
    }
    if state
        .allowed_tools
        .as_ref()
        .is_some_and(|allowed| !allowed.contains(name))
    {
        return rpc_error(
            id,
            -32003,
            &format!("tool disabled by node policy: {name}"),
            StatusCode::OK,
        );
    }
    if state.fleet_mode && requires_approval(name) {
        let message = state
            .approval_secret
            .as_deref()
            .map(|secret| {
                verify_approval(
                    secret,
                    &state.node_id,
                    name,
                    &args,
                    headers
                        .get("x-trussium-approval")
                        .and_then(|v| v.to_str().ok()),
                    headers
                        .get("x-trussium-run-id")
                        .and_then(|v| v.to_str().ok()),
                    &state.approval_state_path,
                )
            })
            .unwrap_or_else(|| Some("fleet approval secret is not configured".into()));
        if let Some(message) = message {
            return rpc_error(id, -32003, &message, StatusCode::OK);
        }
    }
    let result: Result<Value, String> = match name {
        "get_workspace_info" => {
            Ok(json!({"working_directory": state.root_path.display().to_string()}))
        }
        "read_file" => read_file(&state.workspace, &args),
        "write_file" => write_file(&state.workspace, &args),
        "edit_file" => edit_file(&state.workspace, &args),
        "search_files" => search_files(&state.workspace, &args),
        "run_command" => run_command(&state.root_path, &args).await,
        "update_sandbox" => {
            self_update::stage_and_schedule(args["version"].as_str().unwrap()).await
        }
        #[cfg(feature = "desktop")]
        "app_list_windows" => state.desktop.list_windows().await,
        #[cfg(feature = "desktop")]
        "app_focus" => {
            state
                .desktop
                .focus_app(args["app_name"].as_str().unwrap())
                .await
        }
        #[cfg(feature = "browser")]
        "browser_navigate" => state.browser.navigate(args["url"].as_str().unwrap()).await,
        #[cfg(feature = "browser")]
        "browser_click" => {
            state
                .browser
                .click(args["selector"].as_str().unwrap())
                .await
        }
        #[cfg(feature = "browser")]
        "browser_click_at" => {
            state
                .browser
                .click_at(args["x"].as_i64().unwrap(), args["y"].as_i64().unwrap())
                .await
        }
        #[cfg(feature = "browser")]
        "browser_type" => {
            state
                .browser
                .type_text(
                    args["selector"].as_str().unwrap(),
                    args["text"].as_str().unwrap(),
                )
                .await
        }
        #[cfg(feature = "browser")]
        "browser_type_text" => {
            state
                .browser
                .type_active(
                    args["text"].as_str().unwrap(),
                    args["submit"].as_bool().unwrap_or(false),
                )
                .await
        }
        #[cfg(feature = "browser")]
        "browser_press_key" => state.browser.press_key(args["key"].as_str().unwrap()).await,
        #[cfg(feature = "browser")]
        "browser_scroll" => {
            state
                .browser
                .scroll(
                    args["delta_x"].as_i64().unwrap_or(0),
                    args["delta_y"].as_i64().unwrap_or(500),
                )
                .await
        }
        #[cfg(feature = "browser")]
        "browser_back" => state.browser.back().await,
        #[cfg(feature = "browser")]
        "browser_forward" => state.browser.forward().await,
        #[cfg(feature = "browser")]
        "browser_screenshot" => {
            state
                .browser
                .screenshot(
                    args["full_page"].as_bool().unwrap_or(false),
                    args["max_dim"].as_u64().map(|value| value as u32),
                )
                .await
        }
        #[cfg(feature = "desktop")]
        "desktop_screenshot" => {
            state
                .desktop
                .screenshot(
                    args.get("max_dim")
                        .and_then(Value::as_u64)
                        .map(|v| v as u32),
                )
                .await
        }
        #[cfg(feature = "desktop")]
        "desktop_click" => {
            state
                .desktop
                .click(
                    args["x"].as_i64().unwrap() as i32,
                    args["y"].as_i64().unwrap() as i32,
                    args.get("button").and_then(Value::as_str).unwrap_or("left"),
                    args.get("clicks").and_then(Value::as_u64).unwrap_or(1) as u32,
                )
                .await
        }
        #[cfg(feature = "desktop")]
        "desktop_type" => {
            state
                .desktop
                .type_text(args["text"].as_str().unwrap())
                .await
        }
        #[cfg(feature = "desktop")]
        "desktop_hotkey" => {
            let keys = args["keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            state.desktop.hotkey(keys).await
        }
        #[cfg(feature = "desktop")]
        "desktop_scroll" => {
            state
                .desktop
                .scroll(
                    args.get("delta_x").and_then(Value::as_i64).unwrap_or(0) as i32,
                    args.get("delta_y").and_then(Value::as_i64).unwrap_or(500) as i32,
                )
                .await
        }
        _ => unreachable!(),
    };
    match result {
        Ok(value) => rpc_result(id, json!({"isError":false,"structuredContent":value})),
        Err(message) => rpc_result(
            id,
            json!({"isError":true,"structuredContent":{"error":message}}),
        ),
    }
}

fn requires_approval(name: &str) -> bool {
    matches!(
        name,
        "write_file" | "edit_file" | "run_command" | "update_sandbox"
    ) || {
        #[cfg(feature = "browser")]
        {
            matches!(
                name,
                "browser_navigate"
                    | "browser_click"
                    | "browser_click_at"
                    | "browser_type"
                    | "browser_type_text"
                    | "browser_press_key"
                    | "browser_scroll"
                    | "browser_back"
                    | "browser_forward"
            )
        }
        #[cfg(not(feature = "browser"))]
        {
            false
        }
    } || {
        #[cfg(feature = "desktop")]
        {
            matches!(
                name,
                "desktop_click"
                    | "desktop_type"
                    | "desktop_hotkey"
                    | "desktop_scroll"
                    | "app_focus"
            )
        }
        #[cfg(not(feature = "desktop"))]
        {
            false
        }
    }
}

fn tool_specs(state: &AppState) -> Vec<Value> {
    #[allow(unused_mut)]
    let mut all = vec![
        json!({"name":"get_workspace_info","description":"Return the configured workspace working directory without executing a shell command.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
        json!({"name":"read_file","description":"Read lines from a file inside the workspace.","inputSchema":{"type":"object","properties":{"path":{"type":"string","minLength":1,"maxLength":512},"start_line":{"type":"integer","minimum":1,"default":1},"end_line":{"type":"integer","minimum":1,"maximum":2000,"default":200}},"required":["path"],"additionalProperties":false}}),
        json!({"name":"write_file","description":"Write a file inside the workspace.","inputSchema":{"type":"object","properties":{"path":{"type":"string","minLength":1,"maxLength":512},"content":{"type":"string"},"overwrite":{"type":"boolean","default":false},},"required":["path","content"],"additionalProperties":false}}),
        json!({"name":"edit_file","description":"Replace target text inside a workspace file.","inputSchema":{"type":"object","properties":{"path":{"type":"string","minLength":1,"maxLength":512},"target":{"type":"string","minLength":1},"replacement":{"type":"string"}},"required":["path","target","replacement"],"additionalProperties":false}}),
        json!({"name":"search_files","description":"Search for a string across workspace files.","inputSchema":{"type":"object","properties":{"query":{"type":"string","minLength":1,"maxLength":500},"path":{"type":"string","minLength":1,"maxLength":512,"default":"."}},"required":["query"],"additionalProperties":false}}),
        json!({"name":"run_command","description":"Execute a shell command inside the workspace root.","inputSchema":{"type":"object","properties":{"command":{"type":"string","minLength":1,"maxLength":4000},"timeout_seconds":{"type":"integer","minimum":1,"maximum":120,"default":30}},"required":["command"],"additionalProperties":false}}),
    ];
    if self_update::available(state.fleet_mode, state.approval_secret.is_some()) {
        all.push(json!({"name":"update_sandbox","description":"Download and verify the latest or a tagged Trussium GitHub release, stage it beside this node, then restart this same node with rollback if health validation fails. The node briefly disconnects during restart.","inputSchema":{"type":"object","properties":{"version":{"type":"string","pattern":"^(latest|v[0-9A-Za-z._-]{1,63})$"}},"required":["version"],"additionalProperties":false}}));
    }
    #[cfg(feature = "browser")]
    if state.browser_available {
        all.extend([
        json!({"name":"browser_navigate","description":"Navigate the headless browser to an http(s) URL.","inputSchema":{"type":"object","properties":{"url":{"type":"string","minLength":1,"maxLength":2048}},"required":["url"],"additionalProperties":false}}),
        json!({"name":"browser_click","description":"Click an element matching a selector in the browser.","inputSchema":{"type":"object","properties":{"selector":{"type":"string","minLength":1,"maxLength":512}},"required":["selector"],"additionalProperties":false}}),
        json!({"name":"browser_click_at","description":"Click at (x, y) viewport coordinates in the browser.","inputSchema":{"type":"object","properties":{"x":{"type":"integer","minimum":0,"maximum":10000},"y":{"type":"integer","minimum":0,"maximum":10000}},"required":["x","y"],"additionalProperties":false}}),
        json!({"name":"browser_type","description":"Type text into an input matching a selector.","inputSchema":{"type":"object","properties":{"selector":{"type":"string","minLength":1,"maxLength":512},"text":{"type":"string","maxLength":4000}},"required":["selector","text"],"additionalProperties":false}}),
        json!({"name":"browser_type_text","description":"Type text into the currently focused element in the browser.","inputSchema":{"type":"object","properties":{"text":{"type":"string","minLength":1,"maxLength":4000},"submit":{"type":"boolean","default":false}},"required":["text"],"additionalProperties":false}}),
        json!({"name":"browser_press_key","description":"Press a keyboard key in the browser.","inputSchema":{"type":"object","properties":{"key":{"type":"string","minLength":1,"maxLength":64}},"required":["key"],"additionalProperties":false}}),
        json!({"name":"browser_scroll","description":"Scroll the browser viewport.","inputSchema":{"type":"object","properties":{"delta_x":{"type":"integer","minimum":-5000,"maximum":5000,"default":0},"delta_y":{"type":"integer","minimum":-5000,"maximum":5000,"default":500}},"additionalProperties":false}}),
        json!({"name":"browser_back","description":"Navigate back in browser history.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
        json!({"name":"browser_forward","description":"Navigate forward in browser history.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
        json!({"name":"browser_screenshot","description":"Capture a base64 PNG screenshot of the browser viewport.","inputSchema":{"type":"object","properties":{"full_page":{"type":"boolean","default":false},"max_dim":{"type":["integer","null"],"minimum":128,"maximum":4096,"default":null}},"additionalProperties":false}}),
        ]);
    }
    #[cfg(feature = "desktop")]
    if state.desktop_enabled {
        all.extend([
            json!({"name":"desktop_screenshot","description":"Capture a base64 PNG screenshot of the native OS desktop.","inputSchema":{"type":"object","properties":{"max_dim":{"type":["integer","null"],"minimum":64,"maximum":8192,"default":null}},"additionalProperties":false}}),
            json!({"name":"desktop_click","description":"Click at (x, y) coordinates on the native OS desktop.","inputSchema":{"type":"object","properties":{"x":{"type":"integer","minimum":0,"maximum":10000},"y":{"type":"integer","minimum":0,"maximum":10000},"button":{"type":"string","enum":["left","right","middle"],"default":"left"},"clicks":{"type":"integer","minimum":1,"maximum":3,"default":1}},"required":["x","y"],"additionalProperties":false}}),
            json!({"name":"desktop_type","description":"Type text into the currently focused native OS application.","inputSchema":{"type":"object","properties":{"text":{"type":"string","minLength":1,"maxLength":4000}},"required":["text"],"additionalProperties":false}}),
            json!({"name":"desktop_hotkey","description":"Press a key combination (e.g. ['cmd', 's']) on the native OS.","inputSchema":{"type":"object","properties":{"keys":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":5}},"required":["keys"],"additionalProperties":false}}),
            json!({"name":"desktop_scroll","description":"Scroll vertically or horizontally on the native OS desktop.","inputSchema":{"type":"object","properties":{"delta_x":{"type":"integer","minimum":-5000,"maximum":5000,"default":0},"delta_y":{"type":"integer","minimum":-5000,"maximum":5000,"default":500}},"additionalProperties":false}}),
            json!({"name":"app_list_windows","description":"List visible native application windows on this computer.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}),
            json!({"name":"app_focus","description":"Launch or bring a native application to the foreground.","inputSchema":{"type":"object","properties":{"app_name":{"type":"string","minLength":1,"maxLength":256}},"required":["app_name"],"additionalProperties":false}}),
        ]);
    }
    all.into_iter()
        .filter(|tool| {
            let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
            state
                .allowed_tools
                .as_ref()
                .is_none_or(|allowed| allowed.contains(name))
        })
        .collect()
}

fn read_file(dir: &Dir, args: &Value) -> Result<Value, String> {
    let path = required_string(args, "path", 512)?;
    let start = uint_arg(args, "start_line", 1, 1, u64::MAX)? as usize;
    let end = uint_arg(args, "end_line", 200, 1, 2000)? as usize;
    let mut file = dir
        .open(path)
        .map_err(|e| format!("File not found: {path} ({e})"))?;
    let metadata = file.metadata().map_err(io_err)?;
    if !metadata.is_file() {
        return Err(format!("File not found: {path}"));
    }
    if metadata.len() as usize > MAX_FILE_BYTES {
        return Err(format!("File exceeds {MAX_FILE_BYTES} bytes limit"));
    }
    let mut content = String::new();
    file.read_to_string(&mut content).map_err(io_err)?;
    let lines: Vec<&str> = content.lines().collect();
    let start_idx = start.saturating_sub(1).min(lines.len());
    let end_idx = end.min(lines.len());
    let selected = if end_idx > start_idx {
        lines[start_idx..end_idx].join("\n")
    } else {
        String::new()
    };
    Ok(
        json!({"path":path,"start_line":start_idx + 1,"end_line":end_idx,"total_lines":lines.len(),"content":selected}),
    )
}

fn write_file(dir: &Dir, args: &Value) -> Result<Value, String> {
    let path = required_string(args, "path", 512)?;
    let content = args
        .get("content")
        .and_then(Value::as_str)
        .ok_or("invalid arguments: content must be a string")?;
    let overwrite = args
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let bytes = content.as_bytes();
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!("Content exceeds {MAX_FILE_BYTES} bytes limit"));
    }
    let path_buf = relative_path(path)?;
    match path_buf.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            dir.create_dir_all(parent).map_err(io_err)?;
        }
        _ => {}
    }
    if dir.exists(&path_buf) && !overwrite {
        return Err(format!("File already exists and overwrite=False: {path}"));
    }
    let mut options = CapOpenOptions::new();
    options.write(true).create(true).truncate(true);
    let mut file = dir.open_with(&path_buf, &options).map_err(io_err)?;
    file.write_all(bytes).map_err(io_err)?;
    Ok(json!({"path":path,"bytes_written":bytes.len()}))
}

fn edit_file(dir: &Dir, args: &Value) -> Result<Value, String> {
    let path = required_string(args, "path", 512)?;
    let target = required_string(args, "target", usize::MAX)?;
    let replacement = args
        .get("replacement")
        .and_then(Value::as_str)
        .ok_or("invalid arguments: replacement must be a string")?;
    if target.is_empty() {
        return Err("invalid arguments: target must not be empty".into());
    }
    let mut file = dir
        .open(path)
        .map_err(|e| format!("File not found: {path} ({e})"))?;
    if file.metadata().map_err(io_err)?.len() as usize > MAX_FILE_BYTES {
        return Err(format!("File exceeds {MAX_FILE_BYTES} bytes limit"));
    }
    let mut existing = String::new();
    file.read_to_string(&mut existing).map_err(io_err)?;
    let count = existing.matches(target).count();
    if count == 0 {
        return Err("Target text not found in file".into());
    }
    let updated = existing.replace(target, replacement);
    if updated.len() > MAX_FILE_BYTES {
        return Err(format!("Updated file exceeds {MAX_FILE_BYTES} bytes limit"));
    }
    let path_buf = relative_path(path)?;
    let mut options = CapOpenOptions::new();
    options.write(true).truncate(true);
    let mut output = dir.open_with(&path_buf, &options).map_err(io_err)?;
    output.write_all(updated.as_bytes()).map_err(io_err)?;
    Ok(json!({"path":path,"replacements":count}))
}

fn search_files(dir: &Dir, args: &Value) -> Result<Value, String> {
    let query = required_string(args, "query", 500)?;
    if query.is_empty() {
        return Err("invalid arguments: query must not be empty".into());
    }
    let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let base = relative_path(path)?;
    if !dir.exists(&base) {
        return Err(format!("Search path not found: {path}"));
    }
    let mut stack = vec![base.clone()];
    let mut matches = Vec::new();
    while let Some(current) = stack.pop() {
        let metadata = match dir.metadata(&current) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if metadata.is_dir() {
            let entries = match dir.read_dir(&current) {
                Ok(it) => it,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                if entry.file_type().map(|ty| ty.is_symlink()).unwrap_or(true) {
                    continue;
                }
                stack.push(current.join(entry.file_name()));
            }
            continue;
        }
        if !metadata.is_file() || metadata.len() as usize > MAX_FILE_BYTES {
            continue;
        }
        let mut file = match dir.open(&current) {
            Ok(file) => file,
            Err(_) => continue,
        };
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            continue;
        }
        for (index, line) in text.lines().enumerate() {
            if line.contains(query) {
                matches.push(json!({"path":current.to_string_lossy(),"line":index + 1,"text":line.chars().take(300).collect::<String>()}));
                if matches.len() >= MAX_SEARCH_MATCHES {
                    return Ok(json!({"query":query,"matches":matches,"truncated":true}));
                }
            }
        }
    }
    Ok(json!({"query":query,"matches":matches,"truncated":false}))
}

async fn run_command(root: &Path, args: &Value) -> Result<Value, String> {
    let command = required_string(args, "command", 4000)?;
    if command.is_empty() {
        return Err("invalid arguments: command must not be empty".into());
    }
    let seconds = uint_arg(args, "timeout_seconds", 30, 1, 120)?;
    #[cfg(windows)]
    let mut child = Command::new("cmd")
        .args(["/C", command])
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(io_err)?;
    #[cfg(not(windows))]
    let mut child = Command::new("sh")
        .args(["-c", command])
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(io_err)?;
    let stdout = child.stdout.take().ok_or("cannot capture stdout")?;
    let stderr = child.stderr.take().ok_or("cannot capture stderr")?;
    let out_task = tokio::spawn(read_capped(stdout));
    let err_task = tokio::spawn(read_capped(stderr));
    let status = match timeout(Duration::from_secs(seconds), child.wait()).await {
        Ok(result) => result.map_err(io_err)?,
        Err(_) => {
            let _ = child.kill().await;
            return Err(format!("Command timed out after {seconds}s"));
        }
    };
    let stdout = out_task.await.map_err(|e| e.to_string())?;
    let stderr = err_task.await.map_err(|e| e.to_string())?;
    Ok(
        json!({"exit_code":status.code(),"stdout":String::from_utf8_lossy(&stdout),"stderr":String::from_utf8_lossy(&stderr)}),
    )
}

async fn read_capped<R: AsyncRead + Unpin>(mut reader: R) -> Vec<u8> {
    let mut capped = Vec::with_capacity(MAX_OUTPUT_BYTES);
    let mut buffer = [0_u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(size) => {
                let remaining = MAX_OUTPUT_BYTES.saturating_sub(capped.len());
                capped.extend_from_slice(&buffer[..size.min(remaining)]);
            }
        }
    }
    capped
}

fn verify_approval(
    secret: &str,
    node_id: &str,
    tool: &str,
    args: &Value,
    header: Option<&str>,
    run_id: Option<&str>,
    state_path: &Path,
) -> Option<String> {
    let Some(header) = header else {
        return Some("approval permit required".into());
    };
    let mut parts = header.split('.');
    if parts.next() != Some("v1") {
        return Some("invalid approval permit".into());
    }
    let (Some(encoded), Some(signature), None) = (parts.next(), parts.next(), parts.next()) else {
        return Some("invalid approval permit".into());
    };
    let Ok(provided) = URL_SAFE_NO_PAD.decode(signature) else {
        return Some("invalid approval permit".into());
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return Some("invalid approval permit".into());
    };
    mac.update(format!("v1.{encoded}").as_bytes());
    if mac.verify_slice(&provided).is_err() {
        return Some("invalid approval permit".into());
    }
    let Ok(payload_bytes) = URL_SAFE_NO_PAD.decode(encoded) else {
        return Some("invalid approval permit".into());
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&payload_bytes) else {
        return Some("invalid approval permit".into());
    };
    if canonical_json(&payload).as_bytes() != payload_bytes {
        return Some("invalid approval permit".into());
    }
    let now = now_seconds();
    let issued = payload.get("issued_at").and_then(Value::as_u64);
    let expires = payload.get("expires_at").and_then(Value::as_u64);
    if payload.get("node_id").and_then(Value::as_str) != Some(node_id)
        || payload.get("tool").and_then(Value::as_str) != Some(tool)
        || payload
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            != run_id
    {
        return Some("approval permit target mismatch".into());
    }
    let digest = hex_digest(canonical_json(args).as_bytes());
    if payload.get("arguments_sha256").and_then(Value::as_str) != Some(digest.as_str()) {
        return Some("approval permit arguments mismatch".into());
    }
    let (Some(issued), Some(expires)) = (issued, expires) else {
        return Some("approval permit expired or invalid".into());
    };
    if issued > now + 5
        || expires <= now
        || expires <= issued
        || expires - issued > MAX_APPROVAL_TTL
    {
        return Some("approval permit expired or invalid".into());
    }
    let Some(nonce) = payload
        .get("nonce")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 128)
    else {
        return Some("invalid approval permit".into());
    };
    match consume_nonce(state_path, nonce, expires, now) {
        Ok(()) => {}
        Err(NonceError::AlreadyUsed) => return Some("approval permit already used".into()),
        Err(NonceError::Unavailable) => return Some("approval permit state unavailable".into()),
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
enum NonceError {
    AlreadyUsed,
    Unavailable,
}

fn initialize_approval_store(path: &Path) -> rusqlite::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    }
    let connection = Connection::open(path)?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    connection.execute(
        "CREATE TABLE IF NOT EXISTS used_approval_nonces (nonce TEXT PRIMARY KEY, expires_at INTEGER NOT NULL)",
        [],
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    }
    Ok(())
}

fn consume_nonce(state_path: &Path, nonce: &str, expires: u64, now: u64) -> Result<(), NonceError> {
    initialize_approval_store(state_path).map_err(|_| NonceError::Unavailable)?;
    let mut connection = Connection::open(state_path).map_err(|_| NonceError::Unavailable)?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|_| NonceError::Unavailable)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| NonceError::Unavailable)?;
    transaction
        .execute(
            "DELETE FROM used_approval_nonces WHERE expires_at <= ?1",
            [now],
        )
        .map_err(|_| NonceError::Unavailable)?;
    let inserted = transaction
        .execute(
            "INSERT OR IGNORE INTO used_approval_nonces (nonce, expires_at) VALUES (?1, ?2)",
            params![nonce, expires],
        )
        .map_err(|_| NonceError::Unavailable)?;
    if inserted == 0 {
        return Err(NonceError::AlreadyUsed);
    }
    transaction.commit().map_err(|_| NonceError::Unavailable)
}

fn authorized(headers: &HeaderMap, expected: Option<&str>, platform_auth: bool) -> bool {
    let Some(expected) = expected else {
        return platform_auth;
    };
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(token) = value.strip_prefix("Bearer ").map(str::trim) else {
        return false;
    };
    token.as_bytes().ct_eq(expected.as_bytes()).into()
}

fn configured_tools(fleet_mode: bool) -> Option<BTreeSet<String>> {
    let configured = env::var("SANDBOX_ALLOWED_TOOLS").unwrap_or_default();
    let mut allowed: BTreeSet<String> = if configured.split(',').any(|tool| !tool.trim().is_empty())
    {
        configured
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    } else if fleet_mode {
        #[allow(unused_mut)]
        let mut set: BTreeSet<String> = DEFAULT_NODE_TOOLS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        #[cfg(feature = "desktop")]
        if desktop_env_enabled() {
            set.extend(DESKTOP_TOOL_NAMES.iter().map(|s| (*s).to_string()));
        }
        set
    } else {
        return None;
    };
    if fleet_mode && !env_bool("SANDBOX_UNSAFE_HOST_SHELL") {
        allowed.remove("run_command");
    }
    Some(allowed)
}

fn required_string<'a>(args: &'a Value, key: &str, max: usize) -> Result<&'a str, String> {
    let Some(value) = args.get(key).and_then(Value::as_str) else {
        return Err(format!("invalid arguments: {key} must be a string"));
    };
    if value.is_empty() || value.chars().count() > max {
        return Err(format!("invalid arguments: {key} has invalid length"));
    }
    Ok(value)
}

fn validate_args(name: &str, args: &Value) -> Result<(), String> {
    let object = args
        .as_object()
        .ok_or_else(|| "arguments must be an object".to_string())?;
    let allowed: &[&str] = match name {
        "get_workspace_info" => &[],
        "read_file" => &["path", "start_line", "end_line"],
        "write_file" => &["path", "content", "overwrite"],
        "edit_file" => &["path", "target", "replacement"],
        "search_files" => &["query", "path"],
        "run_command" => &["command", "timeout_seconds"],
        "update_sandbox" => &["version"],
        #[cfg(feature = "browser")]
        "browser_navigate" => &["url"],
        #[cfg(feature = "browser")]
        "browser_click" => &["selector"],
        #[cfg(feature = "browser")]
        "browser_click_at" => &["x", "y"],
        #[cfg(feature = "browser")]
        "browser_type" => &["selector", "text"],
        #[cfg(feature = "browser")]
        "browser_type_text" => &["text", "submit"],
        #[cfg(feature = "browser")]
        "browser_press_key" => &["key"],
        #[cfg(feature = "browser")]
        "browser_scroll" => &["delta_x", "delta_y"],
        #[cfg(feature = "browser")]
        "browser_back" | "browser_forward" => &[],
        #[cfg(feature = "browser")]
        "browser_screenshot" => &["full_page", "max_dim"],
        #[cfg(feature = "desktop")]
        "desktop_screenshot" => &["max_dim"],
        #[cfg(feature = "desktop")]
        "desktop_click" => &["x", "y", "button", "clicks"],
        #[cfg(feature = "desktop")]
        "desktop_type" => &["text"],
        #[cfg(feature = "desktop")]
        "desktop_hotkey" => &["keys"],
        #[cfg(feature = "desktop")]
        "desktop_scroll" => &["delta_x", "delta_y"],
        #[cfg(feature = "desktop")]
        "app_list_windows" => &[],
        #[cfg(feature = "desktop")]
        "app_focus" => &["app_name"],
        _ => return Err(format!("unknown tool: {name}")),
    };
    if let Some(extra) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("invalid arguments: unexpected field `{extra}`"));
    }
    match name {
        "get_workspace_info" => {}
        #[cfg(feature = "desktop")]
        "app_list_windows" => {}
        #[cfg(feature = "desktop")]
        "app_focus" => {
            required_string(args, "app_name", 256)?;
        }
        "read_file" => {
            required_string(args, "path", 512)?;
            let _ = uint_arg(args, "start_line", 1, 1, u64::MAX)?;
            let _ = uint_arg(args, "end_line", 200, 1, 2000)?;
        }
        "write_file" => {
            required_string(args, "path", 512)?;
            if args.get("content").and_then(Value::as_str).is_none() {
                return Err("invalid arguments: content must be a string".into());
            }
            if args.get("overwrite").is_some()
                && args.get("overwrite").and_then(Value::as_bool).is_none()
            {
                return Err("invalid arguments: overwrite must be a boolean".into());
            }
        }
        "edit_file" => {
            required_string(args, "path", 512)?;
            required_string(args, "target", usize::MAX)?;
            if args.get("replacement").and_then(Value::as_str).is_none() {
                return Err("invalid arguments: replacement must be a string".into());
            }
        }
        "search_files" => {
            required_string(args, "query", 500)?;
            if args.get("path").is_some() {
                required_string(args, "path", 512)?;
            }
        }
        "run_command" => {
            required_string(args, "command", 4000)?;
            let _ = uint_arg(args, "timeout_seconds", 30, 1, 120)?;
        }
        "update_sandbox" => {
            let version = required_string(args, "version", 64)?;
            if version != "latest" && !version.starts_with('v') {
                return Err(
                    "invalid arguments: version must be latest or a v-prefixed release tag".into(),
                );
            }
        }
        #[cfg(feature = "browser")]
        "browser_navigate" => {
            required_string(args, "url", 2048)?;
        }
        #[cfg(feature = "browser")]
        "browser_click" => {
            required_string(args, "selector", 512)?;
        }
        #[cfg(feature = "browser")]
        "browser_click_at" => {
            let _ = uint_arg(args, "x", 0, 0, 10000)?;
            let _ = uint_arg(args, "y", 0, 0, 10000)?;
        }
        #[cfg(feature = "browser")]
        "browser_type" => {
            required_string(args, "selector", 512)?;
            if args
                .get("text")
                .and_then(Value::as_str)
                .is_none_or(|text| text.chars().count() > 4000)
            {
                return Err(
                    "invalid arguments: text must be a string of at most 4000 characters".into(),
                );
            }
        }
        #[cfg(feature = "browser")]
        "browser_type_text" => {
            required_string(args, "text", 4000)?;
            if args.get("submit").is_some() && args["submit"].as_bool().is_none() {
                return Err("invalid arguments: submit must be a boolean".into());
            }
        }
        #[cfg(feature = "browser")]
        "browser_press_key" => {
            required_string(args, "key", 64)?;
        }
        #[cfg(feature = "browser")]
        "browser_scroll" => {
            for key in ["delta_x", "delta_y"] {
                if let Some(value) = args.get(key) {
                    if value
                        .as_i64()
                        .is_none_or(|value| !(-5000..=5000).contains(&value))
                    {
                        return Err(format!("invalid arguments: {key} is out of range"));
                    }
                }
            }
        }
        #[cfg(feature = "browser")]
        "browser_back" | "browser_forward" => {}
        #[cfg(feature = "browser")]
        "browser_screenshot" => {
            if args.get("full_page").is_some() && args["full_page"].as_bool().is_none() {
                return Err("invalid arguments: full_page must be a boolean".into());
            }
            if let Some(value) = args.get("max_dim") {
                if !value.is_null()
                    && value
                        .as_u64()
                        .is_none_or(|dim| !(128..=4096).contains(&dim))
                {
                    return Err("invalid arguments: max_dim is out of range".into());
                }
            }
        }
        #[cfg(feature = "desktop")]
        "desktop_screenshot" => {
            if let Some(value) = args.get("max_dim") {
                if !value.is_null() && value.as_u64().is_none_or(|dim| !(64..=8192).contains(&dim))
                {
                    return Err("invalid arguments: max_dim is out of range".into());
                }
            }
        }
        #[cfg(feature = "desktop")]
        "desktop_click" => {
            for coord in ["x", "y"] {
                let Some(val) = args.get(coord).and_then(Value::as_u64) else {
                    return Err(format!("invalid arguments: {coord} must be an integer"));
                };
                if val > 10000 {
                    return Err(format!("invalid arguments: {coord} is out of range"));
                }
            }
            if let Some(button) = args.get("button") {
                if button
                    .as_str()
                    .is_none_or(|b| !matches!(b, "left" | "right" | "middle"))
                {
                    return Err(
                        "invalid arguments: button must be 'left', 'right', or 'middle'".into(),
                    );
                }
            }
            if args.get("clicks").is_some() {
                let _ = uint_arg(args, "clicks", 1, 1, 3)?;
            }
        }
        #[cfg(feature = "desktop")]
        "desktop_type" => {
            required_string(args, "text", 4000)?;
        }
        #[cfg(feature = "desktop")]
        "desktop_hotkey" => {
            let Some(keys) = args.get("keys").and_then(Value::as_array) else {
                return Err("invalid arguments: keys must be an array".into());
            };
            if keys.is_empty() || keys.len() > 5 {
                return Err("invalid arguments: keys must contain between 1 and 5 items".into());
            }
            for key in keys {
                if key.as_str().is_none_or(str::is_empty) {
                    return Err("invalid arguments: each key must be a non-empty string".into());
                }
            }
        }
        #[cfg(feature = "desktop")]
        "desktop_scroll" => {
            for key in ["delta_x", "delta_y"] {
                if let Some(value) = args.get(key) {
                    if value
                        .as_i64()
                        .is_none_or(|value| !(-5000..=5000).contains(&value))
                    {
                        return Err(format!("invalid arguments: {key} is out of range"));
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn uint_arg(args: &Value, key: &str, default: u64, min: u64, max: u64) -> Result<u64, String> {
    let value = match args.get(key) {
        None => default,
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or_else(|| format!("invalid arguments: {key} must be a positive integer"))?,
        Some(_) => return Err(format!("invalid arguments: {key} must be an integer")),
    };
    if value < min || value > max {
        return Err(format!("invalid arguments: {key} is out of range"));
    }
    Ok(value)
}

fn relative_path(path: &str) -> Result<PathBuf, String> {
    let path = Path::new(path);
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err("Path escapes workspace root".into());
    }
    Ok(path.to_path_buf())
}

fn rpc_result(id: Value, result: Value) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}
fn valid_request_id(id: &Value) -> bool {
    match id {
        Value::Null | Value::String(_) => true,
        Value::Number(number) => number.as_i64().is_some() || number.as_u64().is_some(),
        _ => false,
    }
}
fn rpc_error(id: Value, code: i64, message: &str, status: StatusCode) -> Response {
    (
        status,
        Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})),
    )
        .into_response()
}
fn io_err(error: std::io::Error) -> String {
    error.to_string()
}
fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn hostname() -> String {
    env::var("HOSTNAME")
        .or_else(|_| env::var("COMPUTERNAME"))
        .or_else(|_| System::host_name().ok_or(std::env::VarError::NotPresent))
        .unwrap_or_else(|_| "localhost".into())
}
fn configured_discovery_hostname() -> String {
    let value = env::var("SANDBOX_MDNS_HOSTNAME")
        .or_else(|_| env::var("SANDBOX_DISCOVERY_HOSTNAME"))
        .unwrap_or_else(|_| hostname());
    let host = value.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.ends_with(".local") {
        host
    } else {
        format!("{host}.local")
    }
}
fn env_bool(name: &str) -> bool {
    env::var(name)
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("true")
}
#[cfg(feature = "desktop")]
fn desktop_env_enabled() -> bool {
    env::var("SANDBOX_ENABLE_DESKTOP")
        .map(|v| {
            let trimmed = v.trim();
            trimmed.eq_ignore_ascii_case("true") || trimmed == "1"
        })
        .unwrap_or(false)
}
#[cfg(feature = "desktop")]
fn desktop_capability_enabled(state: &AppState) -> bool {
    state.desktop_enabled
        && state.allowed_tools.as_ref().is_none_or(|allowed| {
            DESKTOP_TOOL_NAMES
                .iter()
                .any(|tool| allowed.contains(*tool))
        })
}
fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let items: Vec<String> = map
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap_or_default(),
                        canonical_json(v)
                    )
                })
                .collect();
            format!("{{{}}}", items.join(","))
        }
        Value::Array(list) => format!(
            "[{}]",
            list.iter()
                .map(canonical_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}
fn prometheus_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('"', "\\\"")
}
fn disk_free_for(root: &Path) -> u64 {
    Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage())
        .iter()
        .filter(|disk| root.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| disk.available_space())
        .unwrap_or(0)
}
async fn detect_nvidia_gpu() -> Option<String> {
    let output = timeout(
        Duration::from_secs(2),
        Command::new("nvidia-smi")
            .args(["--query-gpu=name", "--format=csv,noheader"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn python_os_name() -> &'static str {
    match env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

fn python_arch_name() -> &'static str {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => "arm64",
        ("windows", "x86_64") => "AMD64",
        ("windows", "aarch64") => "ARM64",
        (_, arch) => arch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http_body_util::BodyExt;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use tempfile::tempdir;
    use tower::ServiceExt;

    fn state(root: &Path, token: Option<&str>, fleet: bool) -> AppState {
        AppState {
            root_path: root.to_path_buf(),
            workspace: Arc::new(Dir::open_ambient_dir(root, ambient_authority()).unwrap()),
            token: token.map(str::to_string),
            review_token: None,
            platform_auth: false,
            node_id: "node-a".into(),
            approval_secret: Some("a".repeat(40)),
            pairing: None,
            tls_enabled: false,
            approval_state_path: root.join(".approval-state"),
            allowed_tools: if fleet {
                Some(
                    DEFAULT_NODE_TOOLS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                )
            } else {
                None
            },
            fleet_mode: fleet,
            node_info_requests: Arc::new(AtomicU64::new(0)),
            update_dir: root.join(".updates"),
            update_public_key: None,
            update_lock: Arc::new(AsyncMutex::new(())),
            update_gate: Arc::new(AsyncRwLock::new(())),
            update_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(feature = "browser")]
            browser: Arc::new(browser::BrowserSession::default()),
            #[cfg(feature = "browser")]
            browser_available: false,
            #[cfg(feature = "desktop")]
            desktop: Arc::new(desktop::DesktopSession::default()),
            #[cfg(feature = "desktop")]
            desktop_enabled: false,
        }
    }

    fn signed_update_header(
        secret: &str,
        node: &str,
        id: &str,
        action: &str,
        payload: &[u8],
    ) -> String {
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(
            format!(
                "trussium-update-v1\n{node}\n{id}\n{action}\n{}",
                digest_hex(payload)
            )
            .as_bytes(),
        );
        format!("{:x}", mac.finalize().into_bytes())
    }

    fn signed_update_envelope(
        version: &str,
        target: &str,
        artifact: &[u8],
        seed: &[u8; 32],
    ) -> (Vec<u8>, Vec<u8>) {
        let pair = Ed25519KeyPair::from_seed_unchecked(seed).unwrap();
        let manifest = updater::UpdateManifest {
            schema: 1,
            version: version.into(),
            target: target.into(),
            artifact_name: "worker-update.bin".into(),
            sha256: digest_hex(artifact),
            size: artifact.len() as u64,
        };
        let raw = serde_json::to_string(&manifest).unwrap();
        let envelope = updater::SignedUpdateManifest {
            manifest: raw.clone(),
            signature: URL_SAFE_NO_PAD.encode(pair.sign(raw.as_bytes()).as_ref()),
        };
        (
            serde_json::to_vec(&envelope).unwrap(),
            pair.public_key().as_ref().to_vec(),
        )
    }

    fn review_git(root: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .expect("git must be available to test checkout review");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    async fn review_get(app: Router, query: &str, token: Option<&str>) -> (StatusCode, Value) {
        let mut request =
            axum::http::Request::builder().uri(format!("/v1/workspace/review{query}"));
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let response = app
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn pairing_route_fails_closed_without_https() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let app = router(state(root, Some("node-token"), true));
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/pair/claim")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"node_id":"node-a","code":"0123-4567-89AB-CDEF"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn pairing_route_returns_credentials_once_for_selected_node() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let state_path = root.join("pairing-state.json");
        let code = pairing::issue_local_code(&state_path).unwrap();
        let mut app_state = state(root, Some("node-token"), true);
        app_state.tls_enabled = true;
        app_state.pairing = Some(Arc::new(
            pairing::PairingService::new(
                state_path,
                "node-a".into(),
                "node-token".into(),
                "a".repeat(40),
            )
            .unwrap(),
        ));
        let app = router(app_state);
        let body = serde_json::json!({"node_id":"node-a","code":code});
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/pair/claim")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store, no-cache, max-age=0"
        );
        let response_body = to_bytes(response.into_body(), MAX_REQUEST_BYTES)
            .await
            .unwrap();
        let credentials: Value = serde_json::from_slice(&response_body).unwrap();
        assert_eq!(credentials["node_id"], "node-a");
        assert_eq!(credentials["mcp_token"], "node-token");
        assert_eq!(credentials["approval_secret"], "a".repeat(40));

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/pair/claim")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::GONE);
    }

    #[tokio::test]
    async fn hosted_review_returns_working_staged_and_untracked_patches() {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        review_git(&root, &["init", "-b", "main"]);
        fs::write(root.join("tracked.txt"), "base\n").unwrap();
        review_git(&root, &["add", "tracked.txt"]);
        review_git(
            &root,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-m",
                "initial",
            ],
        );
        fs::write(root.join("tracked.txt"), "staged\n").unwrap();
        review_git(&root, &["add", "tracked.txt"]);
        fs::write(root.join("tracked.txt"), "working\n").unwrap();
        fs::write(root.join("odd [name].txt"), "new file\n").unwrap();

        let secret = "private-review-fixture-credential";
        let mut actual = state(&root, Some("mcp-fixture-credential"), true);
        assert_eq!(
            review_get(router(actual.clone()), "", Some(secret)).await.0,
            StatusCode::NOT_FOUND
        );
        actual.review_token = Some(secret.into());
        let app = router(actual);
        assert_eq!(
            review_get(app.clone(), "", Some("mcp-fixture-credential"))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );

        let (status, summary) = review_get(app.clone(), "", Some(secret)).await;
        assert_eq!(status, StatusCode::OK, "{summary}");
        assert_eq!(summary["branch"], "main");
        for (scope, path, line) in [
            ("staged", "tracked.txt", "+staged"),
            ("working", "tracked.txt", "+working"),
            ("untracked", "odd%20%5Bname%5D.txt", "+new file"),
        ] {
            assert!(
                summary["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|file| file["scope"] == scope)
            );
            let query = format!("?scope={scope}&path={path}");
            let (status, patch) = review_get(app.clone(), &query, Some(secret)).await;
            assert_eq!(status, StatusCode::OK, "{patch}");
            assert!(patch["patch"].as_str().unwrap().contains(line), "{patch}");
        }
        assert_eq!(
            review_get(
                app.clone(),
                "?scope=working&path=../elsewhere",
                Some(secret)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hosted_review_does_not_execute_checkout_git_filters() {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        review_git(&root, &["init", "-b", "main"]);
        fs::write(root.join("tracked.txt"), "base\n").unwrap();
        review_git(&root, &["add", "tracked.txt"]);
        fs::write(root.join(".gitattributes"), "*.txt filter=external\n").unwrap();
        review_git(
            &root,
            &[
                "config",
                "filter.external.clean",
                "touch side-effect && cat",
            ],
        );
        fs::write(root.join("tracked.txt"), "changed\n").unwrap();

        let secret = "private-review-fixture-credential";
        let mut actual = state(&root, None, true);
        actual.review_token = Some(secret.into());
        let app = router(actual);
        let (status, patch) =
            review_get(app, "?scope=working&path=tracked.txt", Some(secret)).await;
        assert_eq!(status, StatusCode::OK, "{patch}");
        assert!(
            patch["patch"].as_str().unwrap().contains("+changed"),
            "{patch}"
        );
        assert!(!root.join("side-effect").exists());
    }

    async fn request(
        app: Router,
        method: &str,
        auth: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut builder = axum::http::Request::builder()
            .method(method)
            .uri("/v1/mcp")
            .header("content-type", "application/json");
        if let Some(auth) = auth {
            builder = builder.header("authorization", auth);
        }
        let response = app
            .oneshot(builder.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn approved_request(app: Router, permit: &str, run_id: &str, body: Value) -> Value {
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/mcp")
                    .header("content-type", "application/json")
                    .header("authorization", "Bearer secret")
                    .header("x-trussium-approval", permit)
                    .header("x-trussium-run-id", run_id)
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn test_permit(secret: &str, node_id: &str, run_id: &str, tool: &str, args: &Value) -> String {
        let now = now_seconds();
        test_permit_times(secret, node_id, run_id, tool, args, now, now + 30)
    }

    fn test_permit_times(
        secret: &str,
        node_id: &str,
        run_id: &str,
        tool: &str,
        args: &Value,
        issued_at: u64,
        expires_at: u64,
    ) -> String {
        let payload = json!({
            "node_id":node_id,
            "run_id":run_id,
            "tool":tool,
            "arguments_sha256":hex_digest(canonical_json(args).as_bytes()),
            "issued_at":issued_at,
            "expires_at":expires_at,
            "nonce":format!("rust-test-nonce-{issued_at}-{expires_at}")
        });
        let encoded = URL_SAFE_NO_PAD.encode(canonical_json(&payload).as_bytes());
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("v1.{encoded}").as_bytes());
        format!(
            "v1.{encoded}.{}",
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
        )
    }

    #[tokio::test]
    async fn mcp_requires_bearer_auth_and_lists_supported_tools() {
        let root = tempdir().unwrap();
        let app = router(state(root.path(), Some("correct"), false));
        assert_eq!(
            request(
                app.clone(),
                "POST",
                None,
                json!({"jsonrpc":"2.0","id":1,"method":"ping"})
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        let (status, body) = request(
            app,
            "POST",
            Some("Bearer correct"),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "read_file")
        );
        assert!(
            body["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "get_workspace_info")
        );
    }

    #[tokio::test]
    async fn update_status_is_authenticated_and_reports_only_supported_local_state() {
        let root = tempdir().unwrap();
        let app = router(state(root.path(), Some("node-token"), true));
        let unauthorized = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri("/v1/updates/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri("/v1/updates/status")
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(body["node_id"], "node-a");
        assert_eq!(body["version"], build_version());
        assert_eq!(body["target"], update_target());
        assert_eq!(body["policy"], "manual");
        assert_eq!(body["state"], "idle");
        assert!(body["update"].is_null());
        assert!(matches!(
            body["remote_activation"].as_str(),
            Some("available" | "unavailable")
        ));
    }

    #[tokio::test]
    async fn remote_update_creation_fails_closed_without_https_and_approval_hmac() {
        let root = tempdir().unwrap();
        let app = router(state(root.path(), Some("node-token"), true));
        let body = br#"{"update_id":"123e4567-e89b-12d3-a456-426614174000","manifest":"e30"}"#;
        let no_tls = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/updates")
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .header("x-trussium-update-approval", "bad")
                    .body(Body::from(body.as_slice()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(no_tls.status(), StatusCode::SERVICE_UNAVAILABLE);

        let mut secure_state = state(root.path(), Some("node-token"), true);
        secure_state.tls_enabled = true;
        let app = router(secure_state);
        let bad_hmac = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/updates")
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .header("x-trussium-update-approval", "bad")
                    .body(Body::from(body.as_slice()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_hmac.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn worker_update_activation_waits_for_active_mcp_calls_to_drain() {
        let root = tempdir().unwrap();
        let mut secure_state = state(root.path(), Some("node-token"), false);
        secure_state.tls_enabled = true;
        let app = router(secure_state);
        let update_root = root.path().join(".updates");
        fs::create_dir_all(&update_root).unwrap();
        let id = "123e4567-e89b-12d3-a456-426614174000";
        fs::write(update_root.join("update_id"), id).unwrap();
        fs::write(update_root.join("state"), "staged").unwrap();

        #[cfg(windows)]
        let long_command = "ping -n 2 127.0.0.1 > NUL";
        #[cfg(not(windows))]
        let long_command = "sleep 0.5";
        let mut active_call = tokio::spawn(request(
            app.clone(),
            "POST",
            Some("Bearer node-token"),
            json!({
                "jsonrpc":"2.0",
                "id":2,
                "method":"tools/call",
                "params":{"name":"run_command","arguments":{"command":long_command,"timeout_seconds":3}}
            }),
        ));
        // Give the shell time to start; the request then holds the operation
        // read gate while the command remains in flight.
        tokio::time::sleep(Duration::from_millis(80)).await;
        let approval = signed_update_header(&"a".repeat(40), "node-a", id, "activate", &[]);
        let mut activation = tokio::spawn(async move {
            app.oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(format!("/v1/updates/{id}/activate"))
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .header("x-trussium-update-approval", approval)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        });

        assert!(
            tokio::time::timeout(Duration::from_millis(80), &mut activation)
                .await
                .is_err()
        );
        let (active_status, active_response) =
            tokio::time::timeout(Duration::from_secs(2), &mut active_call)
                .await
                .expect("active tool call should finish before update activation")
                .unwrap();
        assert_eq!(active_status, StatusCode::OK);
        assert_eq!(
            active_response["result"]["structuredContent"]["exit_code"],
            0
        );
        let response = tokio::time::timeout(Duration::from_secs(1), activation)
            .await
            .expect("activation should continue after active MCP calls drain")
            .unwrap();
        // The fixture has no installed service helper, so activation correctly
        // refuses to restart; reaching that response proves the drain gate
        // waited for the in-flight operation first.
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(state_read(&update_root), "staged");
    }

    #[tokio::test]
    async fn mcp_rejects_new_tool_calls_after_update_restart_is_queued() {
        let root = tempdir().unwrap();
        let app_state = state(root.path(), Some("secret"), false);
        app_state.update_pending.store(true, Ordering::Release);
        let app = router(app_state);
        let (status, response) = request(
            app,
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_workspace_info","arguments":{}}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["error"]["code"], -32004);
        assert!(
            response["error"]["message"]
                .as_str()
                .unwrap()
                .contains("temporarily unavailable")
        );
    }

    #[tokio::test]
    async fn failed_update_trigger_reopens_tool_calls() {
        let root = tempdir().unwrap();
        let app_state = state(root.path(), Some("secret"), false);
        #[cfg(windows)]
        let (program, args) = ("cmd", vec!["/C".to_owned(), "exit 1".to_owned()]);
        #[cfg(not(windows))]
        let (program, args) = ("sh", vec!["-c".to_owned(), "exit 1".to_owned()]);

        assert!(!trigger_worker_update(&app_state, program, &args).await);
        assert!(!app_state.update_pending.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn remote_update_creation_persists_exact_signed_envelope_only_after_hmac() {
        let root = tempdir().unwrap();
        let mut secure_state = state(root.path(), Some("node-token"), true);
        secure_state.tls_enabled = true;
        let app = router(secure_state);
        let id = "123e4567-e89b-12d3-a456-426614174000";
        let manifest = URL_SAFE_NO_PAD.encode(br#"{"test":"signed-envelope-bytes"}"#);
        let payload = serde_json::to_vec(&json!({"update_id":id,"manifest":manifest})).unwrap();
        let hmac = signed_update_header(&"a".repeat(40), "node-a", id, "create", &payload);
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/updates")
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .header("x-trussium-update-approval", hmac)
                    .body(Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(
            fs::read(root.path().join(".updates/manifest.json")).unwrap(),
            br#"{"test":"signed-envelope-bytes"}"#
        );
        assert_eq!(
            fs::read_to_string(root.path().join(".updates/update_id")).unwrap(),
            id
        );
        assert_eq!(state_read(&root.path().join(".updates")), "created");
    }

    #[tokio::test]
    async fn remote_update_upload_verifies_signed_artifact_and_activation_fails_closed_without_helper()
     {
        let root = tempdir().unwrap();
        let artifact = b"signed worker fixture v2";
        let (envelope, key) =
            signed_update_envelope("999.0.0", update_target(), artifact, &[7; 32]);
        let id = "123e4567-e89b-12d3-a456-426614174000";
        let mut secure_state = state(root.path(), Some("node-token"), true);
        secure_state.tls_enabled = true;
        secure_state.update_public_key = Some(key);
        let app = router(secure_state);
        let create_body = serde_json::to_vec(&json!({
            "update_id": id,
            "manifest": URL_SAFE_NO_PAD.encode(&envelope),
        }))
        .unwrap();
        let create_hmac =
            signed_update_header(&"a".repeat(40), "node-a", id, "create", &create_body);
        let created = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/updates")
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .header("x-trussium-update-approval", create_hmac)
                    .body(Body::from(create_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::ACCEPTED);

        let artifact_hmac =
            signed_update_header(&"a".repeat(40), "node-a", id, "artifact", artifact);
        let uploaded = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("PUT")
                    .uri(format!("/v1/updates/{id}/artifact"))
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .header("x-trussium-update-approval", artifact_hmac)
                    .body(Body::from(artifact.as_slice()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(uploaded.status(), StatusCode::OK);
        assert_eq!(state_read(&root.path().join(".updates")), "staged");
        assert_eq!(
            fs::read(root.path().join(".updates/artifact.bin")).unwrap(),
            artifact
        );

        let status = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri(format!("/v1/updates/{id}"))
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status.status(), StatusCode::OK);
        let status_body: Value =
            serde_json::from_slice(&status.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(status_body["state"], "staged");
        assert_eq!(status_body["version"], "999.0.0");

        let activation_hmac = signed_update_header(&"a".repeat(40), "node-a", id, "activate", &[]);
        let activation = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(format!("/v1/updates/{id}/activate"))
                    .header(header::AUTHORIZATION, "Bearer node-token")
                    .header("x-trussium-update-approval", activation_hmac)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(activation.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(state_read(&root.path().join(".updates")), "staged");
    }

    #[tokio::test]
    async fn get_workspace_info_returns_canonical_workspace_without_shell() {
        let root = tempdir().unwrap();
        let app = router(state(root.path(), Some("secret"), false));
        let (_, response) = request(
            app,
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_workspace_info","arguments":{}}}),
        )
        .await;
        assert_eq!(
            response["result"]["structuredContent"]["working_directory"],
            root.path().display().to_string()
        );
    }

    #[cfg(feature = "browser")]
    #[test]
    fn browser_contract_is_feature_gated_and_mutations_require_approval() {
        let root = tempdir().unwrap();
        let mut app_state = state(root.path(), Some("secret"), true);
        app_state.allowed_tools = None;
        assert!(
            !tool_specs(&app_state)
                .iter()
                .any(|tool| tool["name"] == "browser_navigate")
        );
        app_state.browser_available = true;
        let names: Vec<String> = tool_specs(&app_state)
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect();
        for name in ["browser_navigate", "browser_click", "browser_screenshot"] {
            assert!(
                names.iter().any(|listed| listed == name),
                "missing browser tool {name}"
            );
        }
        for name in [
            "browser_navigate",
            "browser_click",
            "browser_click_at",
            "browser_type",
            "browser_type_text",
            "browser_press_key",
            "browser_scroll",
            "browser_back",
            "browser_forward",
        ] {
            assert!(requires_approval(name), "{name} must require approval");
        }
        assert!(!requires_approval("browser_screenshot"));
    }

    #[cfg(feature = "browser")]
    #[test]
    fn browser_tool_arguments_are_bounded_and_strict() {
        assert!(validate_args("browser_navigate", &json!({"url":"https://example.com"})).is_ok());
        assert!(browser::validate_url("https://example.com").is_ok());
        assert!(browser::validate_url("http://127.0.0.1:8080/").is_ok());
        assert!(browser::validate_url("file:///etc/passwd").is_err());
        assert!(validate_args("browser_click_at", &json!({"x":10001,"y":0})).is_err());
        assert!(validate_args("browser_type_text", &json!({"text":"hi","submit":"yes"})).is_err());
        assert!(validate_args("browser_scroll", &json!({"delta_x":0,"delta_y":5001})).is_err());
        assert!(validate_args("browser_screenshot", &json!({"max_dim":64})).is_err());
        assert!(validate_args("browser_back", &json!({"unexpected":true})).is_err());
    }

    #[cfg(not(feature = "desktop"))]
    #[test]
    fn desktop_tools_absent_without_feature() {
        let root = tempdir().unwrap();
        let app_state = state(root.path(), Some("secret"), false);
        assert!(!node_capabilities(&app_state).contains(&"desktop"));
        assert!(!tool_specs(&app_state).iter().any(|tool| {
            tool["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("desktop_"))
        }));
    }

    #[cfg(feature = "desktop")]
    #[tokio::test]
    async fn desktop_contract_is_feature_and_env_gated_and_mutations_require_approval() {
        let root = tempdir().unwrap();
        let mut app_state = state(root.path(), Some("secret"), true);
        app_state.allowed_tools = None;

        // Disabled by default (SANDBOX_ENABLE_DESKTOP not enabled)
        assert!(!node_capabilities(&app_state).contains(&"desktop"));
        assert!(!tool_specs(&app_state).iter().any(|tool| {
            tool["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("desktop_"))
        }));
        let (_, unknown_resp) = request(
            router(app_state.clone()),
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"desktop_screenshot","arguments":{}}}),
        )
        .await;
        assert_eq!(unknown_resp["error"]["code"], -32602);

        // Enabled, but excluded by SANDBOX_ALLOWED_TOOLS
        app_state.desktop_enabled = true;
        app_state.allowed_tools = Some(BTreeSet::from(["read_file".into()]));
        assert!(!node_capabilities(&app_state).contains(&"desktop"));
        assert!(!tool_specs(&app_state).iter().any(|tool| {
            tool["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("desktop_"))
        }));

        // Enabled and allowed
        app_state.allowed_tools = None;
        assert!(node_capabilities(&app_state).contains(&"desktop"));
        let specs = tool_specs(&app_state);
        let names: Vec<&str> = specs
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        for name in DESKTOP_TOOL_NAMES {
            assert!(names.contains(name), "missing desktop tool {name}");
        }

        // Verify schemas match Python
        let click_spec = specs.iter().find(|t| t["name"] == "desktop_click").unwrap();
        assert_eq!(click_spec["inputSchema"]["required"], json!(["x", "y"]));
        assert_eq!(
            click_spec["inputSchema"]["additionalProperties"],
            json!(false)
        );
        assert_eq!(
            click_spec["inputSchema"]["properties"]["button"]["enum"],
            json!(["left", "right", "middle"])
        );

        let hotkey_spec = specs
            .iter()
            .find(|t| t["name"] == "desktop_hotkey")
            .unwrap();
        assert_eq!(hotkey_spec["inputSchema"]["required"], json!(["keys"]));
        assert_eq!(
            hotkey_spec["inputSchema"]["properties"]["keys"]["minItems"],
            json!(1)
        );
        assert_eq!(
            hotkey_spec["inputSchema"]["properties"]["keys"]["maxItems"],
            json!(5)
        );

        // Mutating approval enforcement
        for name in [
            "desktop_click",
            "desktop_type",
            "desktop_hotkey",
            "desktop_scroll",
            "app_focus",
        ] {
            assert!(requires_approval(name), "{name} must require approval");
        }
        assert!(!requires_approval("desktop_screenshot"));
        assert!(!requires_approval("app_list_windows"));

        let (_, denied) = request(
            router(app_state),
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"desktop_click","arguments":{"x":10,"y":20}}}),
        )
        .await;
        assert_eq!(denied["error"]["code"], -32003);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn desktop_tool_arguments_are_bounded_and_strict() {
        assert!(validate_args("desktop_screenshot", &json!({})).is_ok());
        assert!(validate_args("desktop_screenshot", &json!({"max_dim": 1280})).is_ok());
        assert!(validate_args("desktop_screenshot", &json!({"max_dim": 32})).is_err());
        assert!(validate_args("desktop_screenshot", &json!({"unexpected": true})).is_err());

        assert!(validate_args("desktop_click", &json!({"x": 100, "y": 200})).is_ok());
        assert!(
            validate_args(
                "desktop_click",
                &json!({"x": 10, "y": 20, "button": "right", "clicks": 2})
            )
            .is_ok()
        );
        assert!(validate_args("desktop_click", &json!({"x": 10001, "y": 0})).is_err());
        assert!(validate_args("desktop_click", &json!({"x": 0})).is_err());
        assert!(
            validate_args("desktop_click", &json!({"x": 0, "y": 0, "button": "side"})).is_err()
        );
        assert!(validate_args("desktop_click", &json!({"x": 0, "y": 0, "clicks": 4})).is_err());

        assert!(validate_args("desktop_type", &json!({"text": "hello"})).is_ok());
        assert!(validate_args("desktop_type", &json!({"text": ""})).is_err());

        assert!(validate_args("desktop_hotkey", &json!({"keys": ["cmd", "s"]})).is_ok());
        assert!(validate_args("desktop_hotkey", &json!({"keys": []})).is_err());
        assert!(
            validate_args(
                "desktop_hotkey",
                &json!({"keys": ["a", "b", "c", "d", "e", "f"]})
            )
            .is_err()
        );

        assert!(validate_args("desktop_scroll", &json!({"delta_x": 0, "delta_y": -300})).is_ok());
        assert!(validate_args("desktop_scroll", &json!({"delta_x": 0, "delta_y": 5001})).is_err());
        assert!(validate_args("app_list_windows", &json!({})).is_ok());
        assert!(validate_args("app_focus", &json!({"app_name": "Safari"})).is_ok());
        assert!(validate_args("app_focus", &json!({"app_name": ""})).is_err());
    }

    #[tokio::test]
    async fn local_node_info_remains_public_without_a_configured_token() {
        let root = tempdir().unwrap();
        let response = router(state(root.path(), None, false))
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri("/node/info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn workspace_reads_and_rejects_parent_traversal() {
        let root = tempdir().unwrap();
        fs::write(root.path().join("hello.txt"), "one\ntwo\n").unwrap();
        let app = router(state(root.path(), Some("secret"), false));
        let (_, result) = request(app.clone(), "POST", Some("Bearer secret"), json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"hello.txt"}}})).await;
        assert_eq!(result["result"]["structuredContent"]["content"], "one\ntwo");
        let (_, escaped) = request(app, "POST", Some("Bearer secret"), json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"../secret"}}})).await;
        assert_eq!(escaped["result"]["isError"], true);
    }

    #[tokio::test]
    async fn fleet_mutation_requires_approval_and_policy_is_reported() {
        let root = tempdir().unwrap();
        let mut app_state = state(root.path(), Some("secret"), true);
        app_state.allowed_tools = Some(BTreeSet::from(["write_file".into()]));
        let app = router(app_state);
        let (_, denied) = request(app.clone(), "POST", Some("Bearer secret"), json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"write_file","arguments":{"path":"new.txt","content":"no"}}})).await;
        assert_eq!(denied["error"]["code"], -32003);
        assert!(!root.path().join("new.txt").exists());
        let (_, shell_denied) = request(app, "POST", Some("Bearer secret"), json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"true"}}})).await;
        assert_eq!(shell_denied["error"]["code"], -32003);
    }

    #[tokio::test]
    async fn harness_approval_permit_is_single_use_and_argument_bound() {
        let root = tempdir().unwrap();
        let mut app_state = state(root.path(), Some("secret"), true);
        app_state.allowed_tools = Some(BTreeSet::from(["read_file".into(), "write_file".into()]));
        let app = router(app_state);
        let args = json!({"path":"approved.txt","content":"approved"});
        let secret = "a".repeat(40);
        let permit = test_permit(&secret, "node-a", "run-123", "write_file", &args);
        let body = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write_file","arguments":args}});
        let accepted = approved_request(app.clone(), &permit, "run-123", body.clone()).await;
        assert_eq!(accepted["result"]["isError"], false);
        assert_eq!(
            fs::read_to_string(root.path().join("approved.txt")).unwrap(),
            "approved"
        );
        let replay = approved_request(app, &permit, "run-123", body).await;
        assert_eq!(replay["error"]["code"], -32003);
        assert_eq!(replay["error"]["message"], "approval permit already used");
    }

    #[tokio::test]
    async fn expired_harness_approval_permit_cannot_mutate_workspace() {
        let root = tempdir().unwrap();
        let mut app_state = state(root.path(), Some("secret"), true);
        app_state.allowed_tools = Some(BTreeSet::from(["write_file".into()]));
        let app = router(app_state);
        let args = json!({"path":"expired.txt","content":"must not be written"});
        let now = now_seconds();
        let permit = test_permit_times(
            &"a".repeat(40),
            "node-a",
            "run-expired",
            "write_file",
            &args,
            now - 60,
            now - 1,
        );
        let result = approved_request(
            app,
            &permit,
            "run-expired",
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"write_file","arguments":args}}),
        ).await;
        assert_eq!(
            result["error"]["message"],
            "approval permit expired or invalid"
        );
        assert!(!root.path().join("expired.txt").exists());
    }

    #[tokio::test]
    async fn invalid_signature_and_target_mismatch_cannot_mutate_workspace() {
        let root = tempdir().unwrap();
        let mut app_state = state(root.path(), Some("secret"), true);
        app_state.allowed_tools = Some(BTreeSet::from(["write_file".into()]));
        let app = router(app_state);
        let args = json!({"path":"denied.txt","content":"must not be written"});
        let body = json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"write_file","arguments":args}});
        let permit = test_permit(
            &"a".repeat(40),
            "node-a",
            "run-allowed",
            "write_file",
            &args,
        );
        let (encoded, signature) = permit.rsplit_once('.').unwrap();
        let mut invalid_signature = signature.to_string();
        let replacement = if invalid_signature.starts_with('A') {
            'B'
        } else {
            'A'
        };
        invalid_signature.replace_range(..1, &replacement.to_string());
        let invalid = approved_request(
            app.clone(),
            &format!("{encoded}.{invalid_signature}"),
            "run-allowed",
            body.clone(),
        )
        .await;
        assert_eq!(invalid["error"]["message"], "invalid approval permit");

        let mismatch = approved_request(app, &permit, "different-run", body).await;
        assert_eq!(
            mismatch["error"]["message"],
            "approval permit target mismatch"
        );
        assert!(!root.path().join("denied.txt").exists());
    }

    #[tokio::test]
    async fn unlisted_tool_is_denied_even_with_valid_approval() {
        let root = tempdir().unwrap();
        let mut app_state = state(root.path(), Some("secret"), true);
        app_state.allowed_tools = Some(BTreeSet::from(["read_file".into()]));
        let app = router(app_state);
        let args = json!({"path":"not-allowed.txt","content":"must not be written"});
        let permit = test_permit(
            &"a".repeat(40),
            "node-a",
            "run-allowlist",
            "write_file",
            &args,
        );
        let result = approved_request(
            app,
            &permit,
            "run-allowlist",
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"write_file","arguments":args}}),
        ).await;
        assert_eq!(result["error"]["code"], -32003);
        assert!(!root.path().join("not-allowed.txt").exists());
    }

    #[tokio::test]
    async fn malformed_tool_arguments_return_json_rpc_invalid_params() {
        let root = tempdir().unwrap();
        let app = router(state(root.path(), Some("secret"), false));
        let (_, result) = request(
            app,
            "POST",
            Some("Bearer secret"),
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"read_file","arguments":{"path":"file.txt","unknown":true}}
            }),
        )
        .await;
        assert_eq!(result["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn invalid_json_rpc_id_and_params_are_rejected() {
        let root = tempdir().unwrap();
        let app = router(state(root.path(), Some("secret"), false));
        let (status, invalid_id) = request(
            app.clone(),
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":true,"method":"ping","params":{}}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(invalid_id["error"]["code"], -32600);

        let (status, invalid_params) = request(
            app,
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":1,"method":"ping","params":[]}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(invalid_params["error"]["code"], -32600);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn workspace_symlink_cannot_read_outside_root() {
        let root = tempdir().unwrap();
        let outside = tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "outside secret").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("outside-link")).unwrap();
        let app = router(state(root.path(), Some("secret"), false));
        let (status, result) = request(
            app.clone(),
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"outside-link/secret.txt"}}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["result"]["isError"], true);

        let (_, write_result) = request(
            app.clone(),
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"write_file","arguments":{"path":"outside-link/new.txt","content":"must stay outside"}}}),
        )
        .await;
        assert_eq!(write_result["result"]["isError"], true);
        assert!(!outside.path().join("new.txt").exists());

        let (_, edit_result) = request(
            app,
            "POST",
            Some("Bearer secret"),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"edit_file","arguments":{"path":"outside-link/secret.txt","target":"outside","replacement":"modified"}}}),
        )
        .await;
        assert_eq!(edit_result["result"]["isError"], true);
        assert_eq!(
            fs::read_to_string(outside.path().join("secret.txt")).unwrap(),
            "outside secret"
        );
    }

    const TEST_TLS_CERT: &str = "\
-----BEGIN CERTIFICATE-----
MIIC6DCCAdCgAwIBAgIUAUYCnZsda92VQnWzObJHuVq2BPAwDQYJKoZIhvcNAQEL
BQAwFDESMBAGA1UEAwwJbG9jYWxob3N0MB4XDTI2MTIyMTA4NDI1MloXDTM2MTIx
ODA4NDI1MlowFDESMBAGA1UEAwwJbG9jYWxob3N0MIIBIjANBgkqhkiG9w0BAQEF
AAOCAQ8AMIIBCgKCAQEAutqkgepa81AiwgAS725HhQIYq/9+sqICeBVZCLp0/Oa4
adMb6RCb34W0IExgnVrvn26hChW+Pi2wnc1tGa4WAr/NtLHwwKPCjwl6NN11//ZE
WLmMivp0XpsF0/y2+FyTMhGpG7cjn4KhKOt2WRxCwqPzGYh3hH87DzVkpVLE4K4h
rvGWutTQsFp0O9/WrEJ3qb/8TMVt4GIwytZzK9GJcWaUFQcBPtQLSeOuowUyV5+7
ZADe505naCPaa4qzEccbEG58Wv6/+Fj+dEhAi2cyat8N/I96aPIobxG6FZo4JrsN
CEDlCsBgrespO1kUu9HBQAA1rPxIxeK6H/KanwrHWQIDAQABozIwMDAdBgNVHQ4E
FgQUy/Qb5WRmZaBVB7EmoNUHXUXLt38wDwYDVR0TAQH/BAUwAwEB/zANBgkqhkiG
9w0BAQsFAAOCAQEAN7XEyRLTgkTQ8foOnK/yCNw3RmlklRs+BuW9jWeQ0VNjkhAT
B4QZqkM3Z4dhlIMlT8aGrvpdaK6JQcsNx0UgKuL351pPRRVRbB8X0ZllEQOFc+vS
il5gztb+GHyOBrPcdpikqWPDPLpNu1nVT3fK2k7A/ODlvBCmxpwTyc1Dn3o2GGZq
Fw9hsDT0miW7D/d4JgY6de6O105D/J87CGl3ddfhYObyzbwOt3ivVECG0L44nAgI
KShFslma+tw5G1z3AZWN24GPKNGIMtFj1xHesHTTYN7+Kqnzoqdxg06NNfFSMcbQ
Z76vBealfDkgpwptFqHg79LsNb0eGwFTARFqRg==
-----END CERTIFICATE-----
";

    const TEST_TLS_KEY: &str = "\
-----BEGIN PRIVATE KEY-----
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC62qSB6lrzUCLC
ABLvbkeFAhir/36yogJ4FVkIunT85rhp0xvpEJvfhbQgTGCdWu+fbqEKFb4+LbCd
zW0ZrhYCv820sfDAo8KPCXo03XX/9kRYuYyK+nRemwXT/Lb4XJMyEakbtyOfgqEo
63ZZHELCo/MZiHeEfzsPNWSlUsTgriGu8Za61NCwWnQ739asQnepv/xMxW3gYjDK
1nMr0YlxZpQVBwE+1AtJ466jBTJXn7tkAN7nTmdoI9prirMRxxsQbnxa/r/4WP50
SECLZzJq3w38j3po8ihvEboVmjgmuw0IQOUKwGCt6yk7WRS70cFAADWs/EjF4rof
8pqfCsdZAgMBAAECggEAGF1BHSWTVW2qEpTS40CEd931nJvUh/NjEghqkx5I+d8V
xcq+tW2yfXtgKOP8pxf/7dCNlBSQuWfYw0LRiosuGI6tAnY/V8ciq+cG9dS4ubcB
Y3ZSUp7kxJ8/K8ykiQ79LIar/86qCPcOD5lgVa8/L0UUgkxOlUrHxyxlor7/p/Ij
qViqr9LAq4WMezDXJUOHh13peXbxey2ROblU3pWXQrZK2R/AekJWEfm+fZxVmn0t
0wNn3YpLvNQJ/HcHOX35BKhdhEAnaSt1oDJLwWDvgRXy4Azo0OaWHVBrzgANgGBk
eZjGZH8rE5Y+hViQbajRx+bMhQ9j8ONar6WO7C3+GQKBgQDgHagTdq0prJK/BgsB
XZaf0Bri9K+M0ty5f80RHaPXsK/Hjnk3Cxz3usPPHjrIlJ0KZzBGgDvURsx42NKc
An/Vy9zSPaTrbBnZOH+0Oa2kDV+HQpolPSpVaZ4ya2Inmf6Az9ErLUd+NyK2mjSD
HRcB2IHg6Ez4U8uAQIu8wqSZFQKBgQDVb+eoAlcuCf1cfA59rdr1C/HqC5O3YOvF
5G5lbZf488J6/9U8JOv8cAykPNLTIHgCewhweJ9pHIZf7OPd8gyVfVOaTweq5cNO
4mxTeFWEazR8BEYZ/v9R2TQMAOtvES5MzRthsVQMyTdBrTK3JlqKqGiVoUsAkjne
k+rID1Q+NQKBgQCCOZlNXfs2qPlIGDnS3E/GowTMdcN//5KUEyfUVzW6AgfR2/6h
Nkrpw9M9iWI85OXvgpAxlxesvErZuZt/XZBsaZ3xaDJpPZIzfzntPkqgdcjZbqDl
HIp5wPpUb8NEIZ4ZuSfgf9n4BA+erTHwMboJr4Wgazs2XHJ2HotT7oH4FQKBgCkI
8sjialB3qzZ0w3R2UHp8aW5N+4BuKeZKHM9zWpyKgQGU3jJKBvTptgR9jSr6Oxh+
/whgqIVU7qDSspyhRLoY9lHcj+TTd9FaxujlYcursNOHHtMwq3XZBKCqLJmV/AjY
BkOqDDbJGM6PtghwX0f5SOI7uGfLtUSNu73q9I9hAoGAEgCrZY4GNDw+z91uVMma
2aa2SxxHUqMca91xAztPgU2UPoKeei3wprXk6bRmyms8zNEkH6AGCI3aszS1P9xS
ULeB3g2M/pFp3sKMfnodANfdDT2FnTG1ccykeUonJPaX+lEajy2lbAlZqHaE8/cK
zUIaaj+r25pN5dH4l5mES3U=
-----END PRIVATE KEY-----
";

    #[tokio::test]
    async fn tls_config_validation_rejects_partial_and_loads_valid_pem() {
        let dir = tempdir().unwrap();
        let cert_path = dir.path().join("cert.pem");
        let key_path = dir.path().join("key.pem");
        fs::write(&cert_path, TEST_TLS_CERT).unwrap();
        fs::write(&key_path, TEST_TLS_KEY).unwrap();

        assert!(load_tls_config(None, None).await.unwrap().is_none());

        let cert_only = load_tls_config(Some(&cert_path), None).await;
        assert!(cert_only.is_err());

        let key_only = load_tls_config(None, Some(&key_path)).await;
        assert!(key_only.is_err());

        let valid = load_tls_config(Some(&cert_path), Some(&key_path))
            .await
            .unwrap();
        assert!(valid.is_some());
    }

    #[test]
    fn normalize_build_version_strips_leading_v_and_handles_empty() {
        assert_eq!(normalize_build_version(Some("v0.21.2")), "0.21.2");
        assert_eq!(normalize_build_version(Some("0.21.2")), "0.21.2");
        assert_eq!(normalize_build_version(Some("  v0.21.2  ")), "0.21.2");
        assert_eq!(normalize_build_version(Some("")), env!("CARGO_PKG_VERSION"));
        assert_eq!(
            normalize_build_version(Some("   ")),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(
            normalize_build_version(Some("v")),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(normalize_build_version(None), env!("CARGO_PKG_VERSION"));
    }

    #[tokio::test]
    async fn mcp_initialize_and_notification_follow_mcp_lifecycle() {
        let dir = tempdir().unwrap();
        let app = router(state(dir.path(), Some("secret"), false));

        let init_response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/mcp")
                    .header("authorization", "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "initialize",
                            "params": {
                                "protocolVersion": "2024-11-05",
                                "capabilities": {},
                                "clientInfo": {"name": "test-client", "version": "1.0.0"}
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(init_response.status(), StatusCode::OK);
        let init_body: Value =
            serde_json::from_slice(&to_bytes(init_response.into_body(), 65536).await.unwrap())
                .unwrap();
        assert_eq!(init_body["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(
            init_body["result"]["serverInfo"]["name"],
            "trussium-mcp-sandbox"
        );
        assert_eq!(
            init_body["result"]["serverInfo"]["version"],
            build_version()
        );
        assert_eq!(
            init_body["result"]["capabilities"]["tools"]["listChanged"],
            false
        );

        let notify_response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/mcp")
                    .header("authorization", "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/initialized",
                            "params": {}
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(notify_response.status(), StatusCode::ACCEPTED);
        assert!(
            to_bytes(notify_response.into_body(), 65536)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn stdio_line_handler_supports_initialize_notifications_and_tool_calls() {
        let dir = tempdir().unwrap();
        let app_state = state(dir.path(), None, false);

        let init_bytes = handle_stdio_line(
            &app_state,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
        )
        .await
        .expect("initialize should return JSON-RPC response");
        let init_json: Value = serde_json::from_slice(&init_bytes).unwrap();
        assert_eq!(init_json["id"], 1);
        assert_eq!(init_json["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(
            init_json["result"]["serverInfo"]["name"],
            "trussium-mcp-sandbox"
        );

        let notify = handle_stdio_line(
            &app_state,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        )
        .await;
        assert!(notify.is_none(), "notifications must not emit stdout lines");

        let list_bytes = handle_stdio_line(
            &app_state,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        )
        .await
        .expect("tools/list should return response");
        let list_json: Value = serde_json::from_slice(&list_bytes).unwrap();
        let tools = list_json["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "get_workspace_info"));

        let call_bytes = handle_stdio_line(
            &app_state,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_workspace_info","arguments":{}}}"#,
        )
        .await
        .expect("tools/call should return response");
        let call_json: Value = serde_json::from_slice(&call_bytes).unwrap();
        assert_eq!(call_json["id"], 3);
        assert!(call_json["result"]["structuredContent"]["working_directory"].is_string());
    }
}
