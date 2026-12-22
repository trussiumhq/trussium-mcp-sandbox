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
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cap_std::fs::{Dir, OpenOptions as CapOpenOptions};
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
    time::{Duration, interval, timeout},
};

#[cfg(feature = "browser")]
mod browser;
#[cfg(feature = "desktop")]
mod desktop;
mod discovery;
mod review;

const MAX_REQUEST_BYTES: usize = 1_048_576;
const MAX_FILE_BYTES: usize = 1_048_576;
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
    approval_state_path: PathBuf,
    allowed_tools: Option<BTreeSet<String>>,
    fleet_mode: bool,
    node_info_requests: Arc<AtomicU64>,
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
    id: Value,
    method: String,
    #[serde(default = "empty_params")]
    params: Value,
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
    let state = AppState {
        root_path: root,
        workspace: Arc::new(workspace),
        token,
        review_token,
        platform_auth: env_bool("CLOUD_RUN_IAM_AUTH"),
        node_id,
        approval_secret,
        approval_state_path,
        allowed_tools,
        fleet_mode,
        node_info_requests: Arc::new(AtomicU64::new(0)),
        #[cfg(feature = "browser")]
        browser: browser_session,
        #[cfg(feature = "browser")]
        browser_available,
        #[cfg(feature = "desktop")]
        desktop: desktop_session,
        #[cfg(feature = "desktop")]
        desktop_enabled,
    };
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
            let _ = tokio::signal::ctrl_c().await;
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
                let _ = tokio::signal::ctrl_c().await;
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

fn router(state: AppState) -> Router {
    let router = Router::new()
        .route("/health/live", get(health_live))
        .route("/node/info", get(node_info))
        .route("/metrics", get(metrics))
        .route("/v1/mcp", post(mcp))
        .route("/v1/workspace/review", get(review::workspace_review));
    #[cfg(feature = "browser")]
    let router = router.route("/v1/browser/stream", get(browser_stream));
    router.with_state(state)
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
    let request: McpRequest = match serde_json::from_slice::<McpRequest>(&body) {
        Ok(value)
            if value.jsonrpc == "2.0"
                && valid_request_id(&value.id)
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
    let id = request.id;
    let valid_id = id.is_null() || id.is_string() || id.as_i64().is_some() || id.as_u64().is_some();
    if !valid_id || !request.params.is_object() {
        return rpc_error(
            id,
            -32600,
            "invalid JSON-RPC request",
            StatusCode::BAD_REQUEST,
        );
    }
    match request.method.as_str() {
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(id, json!({"tools": tool_specs(&state)})),
        "tools/call" => call_tool(&state, &headers, id, request.params).await,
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
    matches!(name, "write_file" | "edit_file" | "run_command")
        || {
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
        }
        || {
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
}
