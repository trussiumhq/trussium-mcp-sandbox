//! Read-only review of the hosted checkout.

#[cfg(windows)]
use std::path::Prefix;
use std::{
    env, fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::Stdio,
};

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::AsyncReadExt,
    process::Command,
    time::{Duration, timeout},
};

use crate::{AppState, authorized};

const MAX_OUTPUT: usize = 180_000;
const MAX_FILES: usize = 1_000;
const MAX_INDEX: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Scope {
    Staged,
    Working,
    Untracked,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewQuery {
    scope: Option<Scope>,
    path: Option<String>,
}

#[derive(Serialize)]
struct ChangedFile {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_path: Option<String>,
    status: char,
    scope: Scope,
}

struct ReviewError(StatusCode, &'static str);

impl IntoResponse for ReviewError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"detail": self.1}))).into_response()
    }
}

const UNAVAILABLE: ReviewError = ReviewError(
    StatusCode::SERVICE_UNAVAILABLE,
    "The sandbox could not read its Git working tree.",
);
const NOT_A_CHECKOUT: ReviewError = ReviewError(
    StatusCode::UNPROCESSABLE_ENTITY,
    "The sandbox workspace has no supported Git checkout.",
);

pub(super) async fn workspace_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ReviewQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Some(token) = state.review_token.as_deref() else {
        return ReviewError(StatusCode::NOT_FOUND, "Workspace review is disabled.").into_response();
    };
    if !authorized(&headers, Some(token), false) {
        return ReviewError(StatusCode::UNAUTHORIZED, "Unauthorized workspace review.")
            .into_response();
    }
    let Ok(Query(query)) = query else {
        return ReviewError(StatusCode::BAD_REQUEST, "Invalid workspace review query.")
            .into_response();
    };
    let result = timeout(Duration::from_secs(8), review(&state, query)).await;
    match result {
        Ok(Ok(result)) => ([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response(),
        Ok(Err(error)) => error.into_response(),
        Err(_) => ReviewError(
            StatusCode::GATEWAY_TIMEOUT,
            "Git review exceeded its time limit.",
        )
        .into_response(),
    }
}

async fn review(state: &AppState, query: ReviewQuery) -> Result<Value, ReviewError> {
    let root = &state.root_path;
    let git_dir = root.join(".git");
    if !fs::symlink_metadata(&git_dir).is_ok_and(|meta| meta.is_dir())
        || !fs::symlink_metadata(git_dir.join("objects")).is_ok_and(|meta| meta.is_dir())
        || git_dir
            .join("objects/info/alternates")
            .symlink_metadata()
            .is_ok()
    {
        return Err(NOT_A_CHECKOUT);
    }

    let mut original = git(root, &git_dir);
    let (branch, _) = output(
        original.args(["symbolic-ref", "--quiet", "--short", "HEAD"]),
        &[0, 1],
    )
    .await?;
    let branch = String::from_utf8_lossy(&branch);
    let branch = branch.trim();
    let mut original = git(root, &git_dir);
    let (head, _) = output(original.args(["rev-parse", "--verify", "HEAD"]), &[0, 128]).await?;
    let head = std::str::from_utf8(&head)
        .map_err(|_| NOT_A_CHECKOUT)?
        .trim();
    if !head.is_empty()
        && (!matches!(head.len(), 40 | 64) || !head.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(NOT_A_CHECKOUT);
    }

    // Use an isolated Git directory for every diff. The checkout can define
    // custom clean filters, hooks and other commands in its own configuration.
    // The diff process needs only content, the index, and the resolved HEAD.
    let workspace = state.workspace.clone();
    let head = head.to_owned();
    let snapshot = tokio::task::spawn_blocking(move || snapshot(&workspace, &head))
        .await
        .map_err(|_| UNAVAILABLE)??;

    let command = || {
        let mut cmd = git(root, snapshot.path());
        cmd.env(
            "GIT_OBJECT_DIRECTORY",
            git_compatible_path(&git_dir.join("objects")),
        );
        cmd
    };

    match (query.scope, query.path) {
        (None, None) => {
            let mut files = Vec::new();
            let mut limited = false;
            for scope in [Scope::Staged, Scope::Working, Scope::Untracked] {
                let (entries, capped) = changed_files(command(), scope).await?;
                files.extend(entries);
                limited |= capped;
            }
            Ok(
                json!({"branch": if branch.is_empty() { "Detached HEAD" } else { branch }, "files": files, "limited": limited}),
            )
        }
        (Some(scope), Some(path)) if is_file_path(&path) => {
            let (entries, _) = changed_files(command(), scope).await?;
            let Some(file) = entries.iter().find(|entry| entry.path == path) else {
                return Err(ReviewError(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "The file is no longer in this change group. Refresh the review.",
                ));
            };
            let mut cmd = command();
            let (patch, limited) = match scope {
                Scope::Untracked => {
                    // Git lists symlinks as files and diffs the link itself.
                    // Require the parent to remain in the workspace, and
                    // exclude directories or special files at the chosen path.
                    let candidate = root.join(&path);
                    let parent_inside = candidate
                        .parent()
                        .and_then(|p| p.canonicalize().ok())
                        .is_some_and(|p| p.starts_with(root));
                    let reviewable = candidate
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_file() || m.is_symlink());
                    if !parent_inside || !reviewable {
                        return Err(ReviewError(
                            StatusCode::UNPROCESSABLE_ENTITY,
                            "This untracked file is unavailable.",
                        ));
                    }
                    output(
                        diff(&mut cmd).args([
                            "--no-index",
                            "--",
                            if cfg!(windows) { "NUL" } else { "/dev/null" },
                            &path,
                        ]),
                        &[0, 1],
                    )
                    .await?
                }
                Scope::Working | Scope::Staged => {
                    diff(&mut cmd);
                    if matches!(scope, Scope::Staged) {
                        cmd.arg("--cached");
                    }
                    cmd.arg("--");
                    if let Some(previous) = &file.previous_path {
                        cmd.arg(previous);
                    }
                    output(cmd.arg(&path), &[0]).await?
                }
            };
            let patch = String::from_utf8_lossy(&patch);
            Ok(json!({"patch": patch, "limited": limited}))
        }
        _ => Err(ReviewError(
            StatusCode::BAD_REQUEST,
            "Select both a valid file path and a change group.",
        )),
    }
}

fn snapshot(workspace: &cap_std::fs::Dir, head: &str) -> Result<TempDir, ReviewError> {
    fn build(workspace: &cap_std::fs::Dir, head: &str) -> io::Result<TempDir> {
        let directory = tempfile::tempdir()?;
        let path = directory.path();
        fs::create_dir(path.join("objects"))?;
        fs::create_dir(path.join("refs"))?;
        fs::create_dir(path.join("info"))?;
        if head.is_empty() {
            fs::write(path.join("HEAD"), "ref: refs/heads/sandbox-review\n")?;
        } else {
            fs::write(path.join("HEAD"), format!("{head}\n"))?;
        }
        if head.len() == 64 {
            fs::write(
                path.join("config"),
                "[core]\nrepositoryformatversion = 1\n[extensions]\nobjectformat = sha256\n",
            )?;
        }
        copy_metadata(workspace, path, "index", MAX_INDEX)?;
        copy_metadata(workspace, path, "info/exclude", MAX_OUTPUT as u64)?;
        Ok(directory)
    }
    build(workspace, head).map_err(|_| UNAVAILABLE)
}

fn copy_metadata(
    workspace: &cap_std::fs::Dir,
    temp: &Path,
    name: &str,
    max: u64,
) -> io::Result<()> {
    let source = format!(".git/{name}");
    match workspace.symlink_metadata(&source) {
        Ok(meta) if !meta.is_file() || meta.len() > max => {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    }
    let mut input = workspace.open(source)?.take(max + 1);
    let mut output = fs::File::create(temp.join(name))?;
    if io::copy(&mut input, &mut output)? > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

fn git(root: &Path, git_dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(git_compatible_path(root))
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "--no-pager",
            "--no-replace-objects",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .arg("--git-dir")
        .arg(git_compatible_path(git_dir))
        .arg("--work-tree")
        .arg(git_compatible_path(root));
    #[cfg(windows)]
    if let Some(system_root) = env::var_os("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", system_root);
    }
    cmd
}

fn git_compatible_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return path.to_path_buf();
        };
        let mut compatible = PathBuf::new();
        match prefix.kind() {
            Prefix::VerbatimDisk(drive) => compatible.push(format!("{}:", char::from(drive))),
            Prefix::VerbatimUNC(server, share) => {
                compatible.push(format!(
                    r"\\{}\{}",
                    server.to_string_lossy(),
                    share.to_string_lossy()
                ));
            }
            _ => return path.to_path_buf(),
        }
        for component in components {
            if matches!(component, Component::RootDir)
                && matches!(prefix.kind(), Prefix::VerbatimUNC(_, _))
            {
                continue;
            }
            compatible.push(component.as_os_str());
        }
        compatible
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

fn diff(cmd: &mut Command) -> &mut Command {
    cmd.args([
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--ignore-submodules=all",
        "--find-renames",
    ])
}

async fn output(cmd: &mut Command, exit_codes: &[i32]) -> Result<(Vec<u8>, bool), ReviewError> {
    #[cfg(test)]
    let diagnostic = format!("{cmd:?}");
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if cfg!(test) {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .kill_on_drop(true)
        .spawn()
        .map_err(|_error| {
            #[cfg(test)]
            eprintln!("Git review could not start {diagnostic}: {_error}");
            UNAVAILABLE
        })?;
    let stdout = child.stdout.take().ok_or(UNAVAILABLE)?;
    let mut bytes = Vec::new();
    stdout
        .take((MAX_OUTPUT + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() > MAX_OUTPUT {
        child.kill().await.map_err(|_| UNAVAILABLE)?;
        bytes.truncate(MAX_OUTPUT);
        return Ok((bytes, true));
    }
    let status = child.wait().await.map_err(|_| UNAVAILABLE)?;
    if !status.code().is_some_and(|code| exit_codes.contains(&code)) {
        #[cfg(test)]
        if let Some(mut stderr) = child.stderr.take() {
            let mut details = Vec::new();
            let _ = stderr.read_to_end(&mut details).await;
            eprintln!(
                "Git review failed {diagnostic} with {status}: {}",
                String::from_utf8_lossy(&details)
            );
        }
        return Err(UNAVAILABLE);
    }
    Ok((bytes, false))
}

fn is_file_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.as_bytes().contains(&0)
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

async fn changed_files(
    mut cmd: Command,
    scope: Scope,
) -> Result<(Vec<ChangedFile>, bool), ReviewError> {
    match scope {
        Scope::Untracked => {
            cmd.args(["ls-files", "--others", "--exclude-standard", "-z", "--"]);
        }
        Scope::Staged | Scope::Working => {
            diff(&mut cmd).args(["--name-status", "-z"]);
            if matches!(scope, Scope::Staged) {
                cmd.arg("--cached");
            }
            cmd.arg("--");
        }
    }
    let (raw, mut limited) = output(&mut cmd, &[0]).await?;
    let mut records = raw
        .split_inclusive(|&byte| byte == 0)
        .filter_map(|record| record.strip_suffix(&[0]));
    let mut files = Vec::new();
    while let Some(field) = records.next() {
        if files.len() >= MAX_FILES {
            limited = true;
            break;
        }
        let (status, path, previous) = if matches!(scope, Scope::Untracked) {
            ('?', field, None)
        } else {
            let Some(&status) = field.first() else {
                continue;
            };
            let Some(path) = records.next() else {
                break;
            };
            if matches!(status, b'R' | b'C') {
                let Some(new) = records.next() else {
                    break;
                };
                (char::from(status), new, Some(path))
            } else {
                (char::from(status), path, None)
            }
        };
        let previous = previous.map(std::str::from_utf8).transpose();
        if let (Ok(path), Ok(previous)) = (std::str::from_utf8(path), previous) {
            if is_file_path(path) && previous.is_none_or(is_file_path) {
                files.push(ChangedFile {
                    path: path.into(),
                    previous_path: previous.map(Into::into),
                    status,
                    scope,
                });
                continue;
            }
        }
        limited = true;
    }
    Ok((files, limited))
}
