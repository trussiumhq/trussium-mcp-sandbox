//! One-time local pairing codes for explicit Harness-to-Sandbox enrollment.
//!
//! The code is displayed only by the Sandbox host's local CLI. The state file
//! stores its digest, expiry, and attempt count, never the code itself.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(unix)]
use std::fs::File;

use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tempfile::NamedTempFile;

const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LIFETIME_SECONDS: u64 = 300;
const MAX_FAILED_ATTEMPTS: u8 = 5;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PairingState {
    code_sha256: String,
    expires_at: u64,
    failed_attempts: u8,
    consumed: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairClaimRequest {
    pub node_id: String,
    pub code: String,
}

#[derive(Debug, Serialize)]
pub struct PairCredentials {
    pub node_id: String,
    pub mcp_token: String,
    pub approval_secret: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PairClaimError {
    Unavailable,
    InvalidOrExpired,
    WrongNode,
    Storage,
}

pub struct PairingService {
    state_path: PathBuf,
    node_id: String,
    token: String,
    approval_secret: String,
    claim_lock: Mutex<()>,
}

impl PairingService {
    pub fn new(
        state_path: PathBuf,
        node_id: String,
        token: String,
        approval_secret: String,
    ) -> Option<Self> {
        if token.is_empty() || approval_secret.len() < 32 || node_id.is_empty() {
            return None;
        }
        Some(Self {
            state_path,
            node_id,
            token,
            approval_secret,
            claim_lock: Mutex::new(()),
        })
    }

    pub fn claim(&self, request: PairClaimRequest) -> Result<PairCredentials, PairClaimError> {
        let _guard = self
            .claim_lock
            .lock()
            .map_err(|_| PairClaimError::Storage)?;
        // The mutex prevents duplicate work through this instance. The
        // sidecar lock also serializes claims and code issuance across
        // separate service processes sharing the state path.
        let _state_lock =
            StateFileLock::acquire(&self.state_path).map_err(|_| PairClaimError::Storage)?;
        if request.node_id != self.node_id {
            return Err(PairClaimError::WrongNode);
        }
        let code = normalize_code(&request.code).ok_or(PairClaimError::InvalidOrExpired)?;
        let mut state = read_state(&self.state_path).map_err(|_| PairClaimError::Unavailable)?;
        if state.consumed
            || state.failed_attempts >= MAX_FAILED_ATTEMPTS
            || state.expires_at <= unix_now()
        {
            return Err(PairClaimError::InvalidOrExpired);
        }
        let candidate = Sha256::digest(code.as_bytes());
        let expected = hex_decode_32(&state.code_sha256).ok_or(PairClaimError::Storage)?;
        if !bool::from(candidate.as_slice().ct_eq(expected.as_slice())) {
            state.failed_attempts = state.failed_attempts.saturating_add(1);
            write_state(&self.state_path, &state).map_err(|_| PairClaimError::Storage)?;
            return Err(PairClaimError::InvalidOrExpired);
        }

        // Consume before returning credentials. A crash after this write can
        // require issuing a fresh code, but can never make the code replayable.
        state.consumed = true;
        write_state(&self.state_path, &state).map_err(|_| PairClaimError::Storage)?;
        Ok(PairCredentials {
            node_id: self.node_id.clone(),
            mcp_token: self.token.clone(),
            approval_secret: self.approval_secret.clone(),
        })
    }
}

/// Generate a 16-character/80-bit Crockford Base32 code, persist only its
/// digest, and return the grouped code for local display by the operator.
pub fn issue_local_code(state_path: &Path) -> Result<String, String> {
    let _state_lock = StateFileLock::acquire(state_path)?;
    let mut bytes = [0_u8; 10];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "OS random source unavailable".to_string())?;
    let mut code = String::with_capacity(16);
    for i in 0..16 {
        let bit = i * 5;
        let byte = bit / 8;
        let shift = 11 - (bit % 8);
        let window = ((bytes[byte] as u16) << 8) | bytes.get(byte + 1).copied().unwrap_or(0) as u16;
        let value = ((window >> shift) & 0x1f) as usize;
        code.push(CODE_ALPHABET[value] as char);
    }
    let digest = Sha256::digest(code.as_bytes());
    let state = PairingState {
        code_sha256: hex_encode(&digest),
        expires_at: unix_now().saturating_add(CODE_LIFETIME_SECONDS),
        failed_attempts: 0,
        consumed: false,
    };
    write_state(state_path, &state)?;
    Ok(format!(
        "{}-{}-{}-{}",
        &code[0..4],
        &code[4..8],
        &code[8..12],
        &code[12..16]
    ))
}

pub fn default_state_path() -> PathBuf {
    if let Some(path) =
        std::env::var_os("SANDBOX_PAIRING_STATE_PATH").filter(|path| !path.is_empty())
    {
        return PathBuf::from(path);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    #[cfg(windows)]
    let relative = PathBuf::from("AppData/Local/Trussium/McpSandbox/pairing-state.json");
    #[cfg(not(windows))]
    let relative = PathBuf::from(".local/share/trussium-mcp-sandbox/pairing-state.json");
    home.join(relative)
}

fn normalize_code(code: &str) -> Option<String> {
    let normalized: String = code
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if normalized.len() != 16 || !normalized.bytes().all(|byte| CODE_ALPHABET.contains(&byte)) {
        return None;
    }
    Some(normalized)
}

fn read_state(path: &Path) -> Result<PairingState, std::io::Error> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(std::io::Error::other)
}

fn write_state(path: &Path, state: &PairingState) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "pairing state path has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec(state).map_err(|error| error.to_string())?;
    // NamedTempFile uses exclusive creation and a distinct random name, so
    // concurrent or stale temporary files cannot be truncated by another
    // writer. persist() atomically replaces the destination on supported
    // platforms (including Windows).
    let mut temp = NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    temp.write_all(&bytes).map_err(|error| error.to_string())?;
    temp.as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temp.persist(path)
        .map_err(|error| error.error.to_string())?;
    #[cfg(unix)]
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Cross-process lock for the shared pairing state file. SQLite's
/// `BEGIN IMMEDIATE` uses OS file locks on Unix and Windows, and the connection
/// is kept alive for the duration of the critical section. The sidecar file is
/// intentionally persistent; deleting it could let processes lock different
/// inodes. SQLite releases the lock if the process exits.
struct StateFileLock {
    _connection: Connection,
}

impl StateFileLock {
    fn acquire(state_path: &Path) -> Result<Self, String> {
        let parent = state_path
            .parent()
            .ok_or_else(|| "pairing state path has no parent".to_string())?;
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
                .map_err(|error| error.to_string())?;
        }
        let lock_path = state_path.with_extension("lock.sqlite");
        let connection = Connection::open_with_flags(
            &lock_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(|error| error.to_string())?;
        connection
            .busy_timeout(std::time::Duration::from_secs(30))
            .map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&lock_path, fs::Permissions::from_mode(0o600))
                .map_err(|error| error.to_string())?;
        }
        connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|error| error.to_string())?;
        Ok(Self {
            _connection: connection,
        })
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn hex_decode_32(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 {
        return None;
    }
    let mut output = [0_u8; 32];
    for (index, byte) in output.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, String, PairingService) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pairing-state.json");
        let code = issue_local_code(&path).unwrap();
        let service = PairingService::new(
            path,
            "worker-a".into(),
            "node-token-value".into(),
            "a".repeat(48),
        )
        .unwrap();
        (directory, code, service)
    }

    #[test]
    fn local_code_has_grouped_format_and_state_does_not_store_code() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pairing-state.json");
        let code = issue_local_code(&path).unwrap();
        assert_eq!(code.len(), 19);
        assert_eq!(code.matches('-').count(), 3);
        let state_text = fs::read_to_string(path).unwrap();
        assert!(!state_text.contains(&code.replace('-', "")));
        assert!(normalize_code(&code).is_some());
        assert!(normalize_code("ABCD-EFGH-IJKL-MNOP").is_none());
    }

    #[test]
    fn claim_is_bound_to_node_and_single_use() {
        let (_directory, code, service) = setup();
        let wrong_node = service.claim(PairClaimRequest {
            node_id: "worker-b".into(),
            code: code.clone(),
        });
        assert_eq!(wrong_node.unwrap_err(), PairClaimError::WrongNode);
        let credentials = service
            .claim(PairClaimRequest {
                node_id: "worker-a".into(),
                code: code.clone(),
            })
            .unwrap();
        assert_eq!(credentials.node_id, "worker-a");
        assert_eq!(credentials.mcp_token, "node-token-value");
        assert_eq!(credentials.approval_secret.len(), 48);
        assert_eq!(
            service
                .claim(PairClaimRequest {
                    node_id: "worker-a".into(),
                    code,
                })
                .unwrap_err(),
            PairClaimError::InvalidOrExpired
        );
    }

    #[test]
    fn independent_service_instances_cannot_replay_one_code_concurrently() {
        use std::{
            sync::{Arc, Barrier},
            thread,
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pairing-state.json");
        let code = issue_local_code(&path).unwrap();
        let make_service = || {
            Arc::new(
                PairingService::new(
                    path.clone(),
                    "worker-a".into(),
                    "node-token-value".into(),
                    "a".repeat(48),
                )
                .unwrap(),
            )
        };
        let first = make_service();
        let second = make_service();
        let barrier = Arc::new(Barrier::new(3));
        let run_claim = |service: Arc<PairingService>, barrier: Arc<Barrier>, code: String| {
            thread::spawn(move || {
                barrier.wait();
                service.claim(PairClaimRequest {
                    node_id: "worker-a".into(),
                    code,
                })
            })
        };
        let first_claim = run_claim(first, barrier.clone(), code.clone());
        let second_claim = run_claim(second, barrier.clone(), code);
        barrier.wait();
        let results = [first_claim.join().unwrap(), second_claim.join().unwrap()];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Err(PairClaimError::InvalidOrExpired)))
                .count(),
            1
        );
    }

    #[test]
    fn failed_claims_are_bounded_and_rotate_invalidates_old_code() {
        let (directory, code, service) = setup();
        for _ in 0..MAX_FAILED_ATTEMPTS {
            assert_eq!(
                service
                    .claim(PairClaimRequest {
                        node_id: "worker-a".into(),
                        code: "0000-0000-0000-0000".into(),
                    })
                    .unwrap_err(),
                PairClaimError::InvalidOrExpired
            );
        }
        assert_eq!(
            service
                .claim(PairClaimRequest {
                    node_id: "worker-a".into(),
                    code,
                })
                .unwrap_err(),
            PairClaimError::InvalidOrExpired
        );
        let path = directory.path().join("pairing-state.json");
        let fresh_code = issue_local_code(&path).unwrap();
        assert!(
            service
                .claim(PairClaimRequest {
                    node_id: "worker-a".into(),
                    code: fresh_code,
                })
                .is_ok()
        );
    }

    #[test]
    fn invalid_credentials_disable_pairing_service() {
        assert!(
            PairingService::new("unused".into(), "node".into(), "".into(), "s".repeat(32))
                .is_none()
        );
        assert!(
            PairingService::new(
                "unused".into(),
                "node".into(),
                "token".into(),
                "short".into()
            )
            .is_none()
        );
    }

    #[test]
    fn expired_code_is_rejected() {
        let (_directory, code, service) = setup();
        let normalized = normalize_code(&code).unwrap();
        let expired = PairingState {
            code_sha256: hex_encode(&Sha256::digest(normalized.as_bytes())),
            expires_at: 0,
            failed_attempts: 0,
            consumed: false,
        };
        write_state(&service.state_path, &expired).unwrap();
        assert_eq!(
            service
                .claim(PairClaimRequest {
                    node_id: "worker-a".into(),
                    code,
                })
                .unwrap_err(),
            PairClaimError::InvalidOrExpired
        );
    }
}
