use super::{
    holder_active, session_holder, utc_stamp_second, SESSION_HOLD_GRACE_SEC, SESSION_STALE_SEC,
};
use fs2::FileExt;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MUTATION_LOCK_FILE: &str = ".lease-mutation.lock";
pub(super) const MUTATION_LOCK_TIMEOUT_MS: u64 = 50;
const MUTATION_LOCK_RETRY_MS: u64 = 5;
pub(super) const TOMBS_PER_RECONCILIATION: usize = 16;
const TOMB_NAME_ATTEMPTS: usize = 8;
static SLOT_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) struct SlotIdentity(String);

impl SlotIdentity {
    pub(super) fn new() -> Self {
        Self(new_token())
    }

    fn parse(value: &str) -> Option<Self> {
        value
            .strip_prefix("identity=")
            .filter(|identity| !identity.is_empty())
            .map(|identity| Self(identity.to_string()))
    }

    fn tomb_component(&self) -> &str {
        &self.0
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HolderMetadata {
    pub(super) token: String,
    pub(super) identity: Option<SlotIdentity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HolderSnapshot {
    metadata: Option<HolderMetadata>,
    modified: Option<SystemTime>,
    length: Option<u64>,
    holder_exists: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LeaseMutationError {
    Contended,
    OsFailure(String),
    TombUnavailable,
}

impl std::fmt::Display for LeaseMutationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Contended => write!(
                formatter,
                "lease mutation lock remained contended for {} ms",
                MUTATION_LOCK_TIMEOUT_MS
            ),
            Self::OsFailure(reason) => {
                write!(
                    formatter,
                    "lease mutation lock operating system failure: {reason}"
                )
            }
            Self::TombUnavailable => {
                formatter.write_str("no safe stale lease tomb name was available")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PruneOutcome {
    Removed,
    Preserved,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ReconciliationOutcome {
    pub(super) visited: usize,
    pub(super) removed: usize,
}

pub(super) struct LeaseMutationGuard {
    file: File,
}

pub(super) trait LeaseMutationStrategy {
    fn acquire(&self, root: &Path) -> Result<LeaseMutationGuard, LeaseMutationError>;
}

struct TimedLeaseMutation;

#[cfg(test)]
pub(super) struct BlockingLeaseMutation;

#[cfg(test)]
pub(super) struct PausedLeaseMutation {
    pub(super) acquired: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
    pub(super) release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

pub(super) struct OwnedSlotGuard {
    lock_root: PathBuf,
    dir: PathBuf,
    token: String,
    identity: SlotIdentity,
    armed: bool,
}

impl OwnedSlotGuard {
    pub(super) fn new(
        lock_root: PathBuf,
        dir: PathBuf,
        token: String,
        identity: SlotIdentity,
    ) -> Self {
        Self {
            lock_root,
            dir,
            token,
            identity,
            armed: true,
        }
    }

    pub(super) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for OwnedSlotGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = remove_slot_if_owned(&self.lock_root, &self.dir, &self.token, &self.identity);
        }
    }
}

impl LeaseMutationGuard {
    fn open(root: &Path) -> Result<File, LeaseMutationError> {
        std::fs::create_dir_all(root)
            .map_err(|error| LeaseMutationError::OsFailure(error.to_string()))?;
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(MUTATION_LOCK_FILE))
            .map_err(|error| LeaseMutationError::OsFailure(error.to_string()))
    }

    pub(super) fn acquire(root: &Path) -> Result<Self, LeaseMutationError> {
        let file = Self::open(root)?;
        let deadline = Instant::now() + Duration::from_millis(MUTATION_LOCK_TIMEOUT_MS);
        loop {
            match FileExt::try_lock_exclusive(&file) {
                Ok(()) => return Ok(Self { file }),
                Err(error) if lock_is_contended(&error) => {
                    if Instant::now() >= deadline {
                        return Err(LeaseMutationError::Contended);
                    }
                    std::thread::sleep(Duration::from_millis(MUTATION_LOCK_RETRY_MS));
                }
                Err(error) => {
                    return Err(LeaseMutationError::OsFailure(error.to_string()));
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn acquire_blocking(root: &Path) -> Result<Self, LeaseMutationError> {
        let file = Self::open(root)?;
        FileExt::lock_exclusive(&file)
            .map_err(|error| LeaseMutationError::OsFailure(error.to_string()))?;
        Ok(Self { file })
    }
}

impl LeaseMutationStrategy for TimedLeaseMutation {
    fn acquire(&self, root: &Path) -> Result<LeaseMutationGuard, LeaseMutationError> {
        LeaseMutationGuard::acquire(root)
    }
}

#[cfg(test)]
impl LeaseMutationStrategy for BlockingLeaseMutation {
    fn acquire(&self, root: &Path) -> Result<LeaseMutationGuard, LeaseMutationError> {
        LeaseMutationGuard::acquire_blocking(root)
    }
}

#[cfg(test)]
impl LeaseMutationStrategy for PausedLeaseMutation {
    fn acquire(&self, root: &Path) -> Result<LeaseMutationGuard, LeaseMutationError> {
        let guard = LeaseMutationGuard::acquire_blocking(root)?;
        if let Some(acquired) = self.acquired.lock().unwrap().take() {
            acquired.send(()).unwrap();
        }
        self.release.lock().unwrap().recv().unwrap();
        Ok(guard)
    }
}

fn lock_is_contended(error: &std::io::Error) -> bool {
    let expected = fs2::lock_contended_error();
    error.kind() == std::io::ErrorKind::WouldBlock
        || error.raw_os_error() == expected.raw_os_error()
}

impl Drop for LeaseMutationGuard {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

pub(super) fn holder_metadata(dir: &Path) -> Option<HolderMetadata> {
    let text = std::fs::read_to_string(session_holder(dir)).ok()?;
    let mut lines = text.lines();
    let token = lines.next()?.to_string();
    let identity = lines.find_map(SlotIdentity::parse);
    Some(HolderMetadata { token, identity })
}

pub(super) fn time_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

fn time_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

pub(super) fn new_token() -> String {
    format!(
        "{}-{}-{}",
        std::process::id(),
        time_nanos(),
        SLOT_COUNTER.fetch_add(1, Ordering::Relaxed) % 100_007
    )
}

pub(super) fn mtime_sec(path: &Path) -> Option<f64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs_f64())
}

pub(super) fn holder_age_sec(dir: &Path) -> Option<f64> {
    let path = session_holder(dir);
    if !path.exists() {
        return None;
    }
    mtime_sec(&path).map(|modified| time_now() - modified)
}

pub(super) fn holder_fresh(dir: &Path) -> bool {
    if holder_metadata(dir)
        .as_ref()
        .map(|metadata| holder_active(&metadata.token, metadata.identity.as_ref()))
        .unwrap_or(false)
    {
        return true;
    }
    holder_age_sec(dir)
        .map(|age| age <= SESSION_STALE_SEC)
        .unwrap_or(false)
}

pub(super) fn holder_racing_grace(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    mtime_sec(dir)
        .map(|modified| {
            time_now() - modified < SESSION_HOLD_GRACE_SEC && !session_holder(dir).exists()
        })
        .unwrap_or(false)
}

pub(super) fn holder_owned(dir: &Path, token: &str, identity: &SlotIdentity) -> bool {
    holder_metadata(dir)
        == Some(HolderMetadata {
            token: token.to_string(),
            identity: Some(identity.clone()),
        })
}

pub(super) fn write_holder_contents(dir: &Path, token: &str, identity: &SlotIdentity) -> bool {
    std::fs::write(
        session_holder(dir),
        format!(
            "{token}\n{}\n{}\nidentity={}\n",
            std::process::id(),
            utc_stamp_second(),
            identity.as_str()
        ),
    )
    .is_ok()
}

pub(super) fn renew_holder(
    lock_root: &Path,
    dir: &Path,
    token: &str,
    identity: &SlotIdentity,
) -> Result<bool, LeaseMutationError> {
    renew_holder_with_strategy(&TimedLeaseMutation, lock_root, dir, token, identity)
}

pub(super) fn renew_holder_with_strategy(
    strategy: &dyn LeaseMutationStrategy,
    lock_root: &Path,
    dir: &Path,
    token: &str,
    identity: &SlotIdentity,
) -> Result<bool, LeaseMutationError> {
    let _mutation = strategy.acquire(lock_root)?;
    if !holder_owned(dir, token, identity) {
        return Ok(false);
    }
    let path = session_holder(dir);
    let bytes = match std::fs::read(&path) {
        Ok(value) => value,
        Err(_) => return Ok(false),
    };
    let mut file = match std::fs::OpenOptions::new().write(true).open(&path) {
        Ok(value) => value,
        Err(_) => return Ok(false),
    };
    use std::io::Write;
    Ok(file.write_all(&bytes).is_ok() && file.sync_all().is_ok())
}

pub(super) fn remove_slot_if_owned(
    lock_root: &Path,
    dir: &Path,
    token: &str,
    identity: &SlotIdentity,
) -> Result<bool, LeaseMutationError> {
    let _mutation = LeaseMutationGuard::acquire(lock_root)?;
    if !holder_owned(dir, token, identity) {
        return Ok(false);
    }
    Ok(remove_protocol_slot(dir))
}

pub(super) fn ownership_matches(
    lock_root: &Path,
    dir: &Path,
    token: &str,
    identity: &SlotIdentity,
) -> Result<bool, LeaseMutationError> {
    let _mutation = LeaseMutationGuard::acquire(lock_root)?;
    Ok(holder_owned(dir, token, identity))
}

pub(super) fn create_exclusive_slot(
    lock_root: &Path,
    slot: &Path,
    token: &str,
    identity: &SlotIdentity,
) -> Result<bool, LeaseMutationError> {
    let _mutation = LeaseMutationGuard::acquire(lock_root)?;
    if slot.exists() || std::fs::create_dir(slot).is_err() {
        return Ok(false);
    }
    if write_holder_contents(slot, token, identity) {
        return Ok(true);
    }
    let _ = remove_protocol_slot(slot);
    Ok(false)
}

pub(super) fn create_shared_slot(
    lock_root: &Path,
    exclusive: &Path,
    slot: &Path,
    token: &str,
    identity: &SlotIdentity,
) -> Result<bool, LeaseMutationError> {
    let _mutation = LeaseMutationGuard::acquire(lock_root)?;
    if exclusive.exists() || std::fs::create_dir(slot).is_err() {
        return Ok(false);
    }
    if write_holder_contents(slot, token, identity) {
        return Ok(true);
    }
    let _ = remove_protocol_slot(slot);
    Ok(false)
}

fn holder_snapshot(dir: &Path) -> HolderSnapshot {
    let path = session_holder(dir);
    let metadata = std::fs::metadata(&path).ok();
    HolderSnapshot {
        metadata: holder_metadata(dir),
        modified: metadata.as_ref().and_then(|value| value.modified().ok()),
        length: metadata.as_ref().map(std::fs::Metadata::len),
        holder_exists: path.exists(),
    }
}

fn snapshot_fresh(snapshot: &HolderSnapshot) -> bool {
    snapshot
        .modified
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .map(|value| time_now() - value.as_secs_f64() <= SESSION_STALE_SEC)
        .unwrap_or(false)
}

fn snapshot_active(snapshot: &HolderSnapshot) -> bool {
    snapshot
        .metadata
        .as_ref()
        .map(|metadata| holder_active(&metadata.token, metadata.identity.as_ref()))
        .unwrap_or(false)
}

fn path_stale(path: &Path, snapshot: &HolderSnapshot) -> bool {
    if snapshot.holder_exists {
        return snapshot.metadata.is_some() && !snapshot_fresh(snapshot);
    }
    mtime_sec(path)
        .map(|modified| time_now() - modified > SESSION_STALE_SEC)
        .unwrap_or(false)
}

fn remove_protocol_slot(path: &Path) -> bool {
    let holder = session_holder(path);
    if holder.exists() && std::fs::remove_file(holder).is_err() {
        return false;
    }
    std::fs::remove_dir(path).is_ok()
}

fn reconcile_parent_locked(parent: &Path, limit: usize) -> ReconciliationOutcome {
    let mut outcome = ReconciliationOutcome::default();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return outcome;
    };
    for entry in entries.flatten() {
        if outcome.visited >= limit {
            break;
        }
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(".stale-") {
            continue;
        }
        outcome.visited += 1;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let snapshot = holder_snapshot(&path);
        if snapshot_active(&snapshot) || !path_stale(&path, &snapshot) {
            continue;
        }
        if remove_protocol_slot(&path) {
            outcome.removed += 1;
        }
    }
    outcome
}

fn reconcile_tomb_locked(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let snapshot = holder_snapshot(path);
    !snapshot_active(&snapshot) && path_stale(path, &snapshot) && remove_protocol_slot(path)
}

fn reconcile_locked(lock_root: &Path, readers: &Path) -> ReconciliationOutcome {
    let first = reconcile_parent_locked(lock_root, TOMBS_PER_RECONCILIATION);
    let remaining = TOMBS_PER_RECONCILIATION.saturating_sub(first.visited);
    let second = reconcile_parent_locked(readers, remaining);
    ReconciliationOutcome {
        visited: first.visited + second.visited,
        removed: first.removed + second.removed,
    }
}

pub(super) fn reconcile_tombs(
    lock_root: &Path,
    readers: &Path,
) -> Result<ReconciliationOutcome, LeaseMutationError> {
    let _mutation = LeaseMutationGuard::acquire(lock_root)?;
    Ok(reconcile_locked(lock_root, readers))
}

fn tomb_base(dir: &Path, snapshot: &HolderSnapshot) -> PathBuf {
    let slot = dir
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let identity = snapshot
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.identity.as_ref())
        .map(SlotIdentity::tomb_component)
        .unwrap_or("legacy");
    dir.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".stale-{slot}-{identity}"))
}

fn available_tomb(dir: &Path, snapshot: &HolderSnapshot) -> Option<PathBuf> {
    let base = tomb_base(dir, snapshot);
    for attempt in 0..TOMB_NAME_ATTEMPTS {
        let candidate = if attempt == 0 {
            base.clone()
        } else {
            base.with_file_name(format!("{}-{attempt}", base.file_name()?.to_string_lossy()))
        };
        if !candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

fn restore_renamed_slot(dir: &Path, tomb: &Path) {
    if dir.exists() {
        return;
    }
    let _ = std::fs::rename(tomb, dir);
}

pub(super) fn prune_stale_slot(
    lock_root: &Path,
    dir: &Path,
) -> Result<PruneOutcome, LeaseMutationError> {
    prune_stale_slot_with_strategy(&TimedLeaseMutation, lock_root, dir)
}

pub(super) fn prune_stale_slot_with_strategy(
    strategy: &dyn LeaseMutationStrategy,
    lock_root: &Path,
    dir: &Path,
) -> Result<PruneOutcome, LeaseMutationError> {
    let _mutation = strategy.acquire(lock_root)?;
    let observed = holder_snapshot(dir);
    if snapshot_active(&observed) || !path_stale(dir, &observed) {
        return Ok(PruneOutcome::Preserved);
    }
    let base = tomb_base(dir, &observed);
    let _ = reconcile_tomb_locked(&base);
    let tomb = available_tomb(dir, &observed).ok_or(LeaseMutationError::TombUnavailable)?;
    if std::fs::rename(dir, &tomb).is_err() {
        return Ok(PruneOutcome::Preserved);
    }
    let renamed = holder_snapshot(&tomb);
    if renamed != observed || snapshot_fresh(&renamed) {
        restore_renamed_slot(dir, &tomb);
        return Ok(PruneOutcome::Preserved);
    }
    if remove_protocol_slot(&tomb) {
        return Ok(PruneOutcome::Removed);
    }
    Ok(PruneOutcome::Preserved)
}
