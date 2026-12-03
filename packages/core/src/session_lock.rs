use crate::diagnostic::Diagnostic;
use crate::execution_context::CommandContext;
use crate::ops::OpResult;
use crate::times::utc_stamp_second;
use crate::{abspath, CliCtx};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SESSION_POLL_SEC: f64 = 0.05;
pub const SESSION_STALE_SEC: f64 = 60.0;
pub const SESSION_HOLD_GRACE_SEC: f64 = 2.0;
pub const SESSION_LOCK_MAX_SPIN: u32 = 6000;

static SLOT_COUNTER: AtomicU64 = AtomicU64::new(0);
static ACTIVE_TOKENS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

thread_local! {
    static SESSION_LOCKS_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EXCLUSIVE_FENCES: std::cell::RefCell<Vec<LeaseFence>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn session_locks_enabled() -> bool {
    SESSION_LOCKS_ENABLED.with(|c| c.get())
}

pub fn with_session_locks_enabled<T, F: FnOnce() -> T>(f: F) -> T {
    struct Reset(Option<bool>);
    impl Drop for Reset {
        fn drop(&mut self) {
            if let Some(prev) = self.0 {
                SESSION_LOCKS_ENABLED.with(|c| c.set(prev));
            }
        }
    }
    let prev = SESSION_LOCKS_ENABLED.with(|c| c.replace(true));
    let _guard = Reset(Some(prev));
    f()
}

#[derive(Debug)]
pub struct SessionExclusiveHold {
    _lease: SessionLease,
}

#[derive(Debug)]
pub struct SessionSharedHold {
    _lease: SessionLease,
}

#[derive(Debug)]
struct SessionLease {
    dir: PathBuf,
    token: String,
    stop: Arc<AtomicBool>,
    _lost: Arc<AtomicBool>,
    renewal: Option<JoinHandle<()>>,
}

#[derive(Clone, Debug)]
struct LeaseFence {
    root: String,
    dir: PathBuf,
    token: String,
    lost: Arc<AtomicBool>,
}

impl Drop for SessionLease {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(renewal) = self.renewal.take() {
            renewal.thread().unpark();
            let _ = renewal.join();
        }
        EXCLUSIVE_FENCES.with(|fences| {
            fences
                .borrow_mut()
                .retain(|fence| fence.token != self.token);
        });
        active_tokens().lock().unwrap().remove(&self.token);
        remove_slot_if_owned(&self.dir, &self.token);
    }
}

fn active_tokens() -> &'static Mutex<HashSet<String>> {
    ACTIVE_TOKENS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn holder_token(dir: &Path) -> Option<String> {
    std::fs::read_to_string(session_holder(dir))
        .ok()?
        .lines()
        .next()
        .map(str::to_string)
}

fn token_active(token: &str) -> bool {
    active_tokens().lock().unwrap().contains(token)
}

fn remove_slot_if_owned(dir: &Path, token: &str) {
    if holder_token(dir).as_deref() == Some(token) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[derive(Debug)]
pub struct SessionLockTimeout {
    pub diag: Diagnostic,
    pub warnings: Vec<Diagnostic>,
}

fn time_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn time_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn mtime_sec(p: &Path) -> Option<f64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    m.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

pub fn session_locks_root(ctx: &impl CommandContext) -> PathBuf {
    Path::new(&abspath(ctx.root())).join(".grove").join("locks")
}

pub fn maybe_migrate_legacy_session_locks(ctx: &impl CommandContext) {
    let root_abs = abspath(ctx.root());
    let legacy = Path::new(&root_abs).join(".grove.locks");
    let fresh = session_locks_root(ctx);
    if fresh.exists() {
        return;
    }
    if !legacy.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(Path::new(&root_abs).join(".grove"));
    let _ = std::fs::rename(&legacy, &fresh);
}

fn session_exclusive_slot(ctx: &impl CommandContext) -> PathBuf {
    session_locks_root(ctx).join("exclusive")
}

fn session_readers_parent(ctx: &impl CommandContext) -> PathBuf {
    session_locks_root(ctx).join("readers")
}

fn session_holder(dir: &Path) -> PathBuf {
    dir.join("holder")
}

fn holder_age_sec(dir: &Path) -> Option<f64> {
    let p = session_holder(dir);
    if !p.exists() {
        return None;
    }
    mtime_sec(&p).map(|m| time_now() - m)
}

fn holder_fresh(dir: &Path) -> bool {
    if holder_token(dir)
        .as_deref()
        .map(token_active)
        .unwrap_or(false)
    {
        return true;
    }
    match holder_age_sec(dir) {
        Some(age) => age <= SESSION_STALE_SEC,
        None => false,
    }
}

fn exclusive_fresh_present(ctx: &impl CommandContext) -> bool {
    let slot = session_exclusive_slot(ctx);
    slot.is_dir() && holder_fresh(&slot)
}

fn holder_racing_grace(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    match mtime_sec(dir) {
        Some(m) => time_now() - m < SESSION_HOLD_GRACE_SEC && !session_holder(dir).exists(),
        None => false,
    }
}

fn session_write_holder(dir: &Path, token: &str) -> bool {
    std::fs::write(
        session_holder(dir),
        format!("{token}\n{}\n{}\n", std::process::id(), utc_stamp_second()),
    )
    .is_ok()
}

fn renew_holder(dir: &Path, token: &str) -> bool {
    if holder_token(dir).as_deref() != Some(token) {
        return false;
    }
    let path = session_holder(dir);
    let bytes = match std::fs::read(&path) {
        Ok(value) => value,
        Err(_) => return false,
    };
    let mut file = match std::fs::OpenOptions::new().write(true).open(&path) {
        Ok(value) => value,
        Err(_) => return false,
    };
    use std::io::Write;
    file.write_all(&bytes).is_ok() && file.sync_all().is_ok()
}

fn renew_or_lose(dir: &Path, token: &str, lost: &AtomicBool) -> bool {
    let renewed = renew_holder(dir, token);
    if !renewed {
        lost.store(true, Ordering::Release);
    }
    renewed
}

fn session_try_mkdir(path: &Path) -> bool {
    std::fs::create_dir(path).is_ok()
}

fn new_token() -> String {
    format!(
        "{}-{}-{}",
        std::process::id(),
        time_nanos(),
        SLOT_COUNTER.fetch_add(1, Ordering::Relaxed) % 100_007
    )
}

fn new_lease(
    ctx: &impl CommandContext,
    dir: PathBuf,
    token: String,
    exclusive: bool,
) -> SessionLease {
    active_tokens().lock().unwrap().insert(token.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let lost = Arc::new(AtomicBool::new(false));
    let renewal_stop = Arc::clone(&stop);
    let renewal_lost = Arc::clone(&lost);
    let renewal_dir = dir.clone();
    let renewal_token = token.clone();
    let renewal = std::thread::spawn(move || {
        while !renewal_stop.load(Ordering::Acquire) {
            std::thread::park_timeout(Duration::from_secs(10));
            if renewal_stop.load(Ordering::Acquire) {
                break;
            }
            if !renew_or_lose(&renewal_dir, &renewal_token, &renewal_lost) {
                break;
            }
        }
    });
    if exclusive {
        EXCLUSIVE_FENCES.with(|fences| {
            fences.borrow_mut().push(LeaseFence {
                root: canonical_context_key(ctx),
                dir: dir.clone(),
                token: token.clone(),
                lost: Arc::clone(&lost),
            });
        });
    }
    SessionLease {
        dir,
        token,
        stop,
        _lost: lost,
        renewal: Some(renewal),
    }
}

pub fn ensure_exclusive_ownership(ctx: &impl CommandContext) -> Result<(), Diagnostic> {
    if !session_locks_enabled() {
        return Ok(());
    }
    let root = canonical_context_key(ctx);
    EXCLUSIVE_FENCES.with(|fences| {
        let fences = fences.borrow();
        let fence = fences
            .iter()
            .find(|fence| fence.root == root)
            .ok_or_else(|| {
                Diagnostic::system_error("exclusive session lock ownership is unavailable")
            })?;
        if fence.lost.load(Ordering::Acquire)
            || holder_token(&fence.dir).as_deref() != Some(&fence.token)
        {
            fence.lost.store(true, Ordering::Release);
            return Err(Diagnostic::system_error_details(
                "exclusive session lock ownership was lost",
                vec![("path".to_string(), fence.dir.display().to_string())],
            ));
        }
        Ok(())
    })
}

fn prune_stale_slot(dir: &Path) -> bool {
    let Some(token) = holder_token(dir) else {
        let _ = std::fs::remove_dir_all(dir);
        return true;
    };
    if token_active(&token) {
        return false;
    }
    let parent = dir.parent().unwrap_or_else(|| Path::new("."));
    let tomb = parent.join(format!(".stale-{}", new_token()));
    if std::fs::rename(dir, &tomb).is_err() {
        return false;
    }
    if holder_token(&tomb).as_deref() != Some(&token) {
        let _ = std::fs::rename(&tomb, dir);
        return false;
    }
    let _ = std::fs::remove_dir_all(tomb);
    true
}

fn push_info(ctx: &impl CommandContext, warn: &mut Vec<Diagnostic>, d: Diagnostic) {
    if !ctx.quiet() {
        warn.push(d);
    }
}

fn prune_stale_exclusive(ctx: &impl CommandContext, warn: &mut Vec<Diagnostic>) {
    let slot = session_exclusive_slot(ctx);
    if !slot.is_dir() {
        return;
    }
    if holder_fresh(&slot) {
        return;
    }
    if holder_racing_grace(&slot) {
        return;
    }
    if holder_age_sec(&slot).is_none() {
        let young = mtime_sec(&slot)
            .map(|m| time_now() - m < SESSION_HOLD_GRACE_SEC)
            .unwrap_or(false);
        if young {
            return;
        }
    }
    if !prune_stale_slot(&slot) {
        return;
    }
    push_info(
        ctx,
        warn,
        Diagnostic::system_warning_details(
            "broke a stale exclusive session lock",
            vec![
                (
                    "stale_after_s".to_string(),
                    (SESSION_STALE_SEC as i64).to_string(),
                ),
                ("path".to_string(), slot.display().to_string()),
            ],
        ),
    );
}

fn prune_stale_readers(ctx: &impl CommandContext, warn: &mut Vec<Diagnostic>) {
    let r = session_readers_parent(ctx);
    if !r.is_dir() {
        return;
    }
    let entries = match std::fs::read_dir(&r) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let d = entry.path();
        if !d.is_dir() {
            continue;
        }
        if holder_fresh(&d) {
            continue;
        }
        if holder_racing_grace(&d) {
            continue;
        }
        if holder_age_sec(&d).is_none() {
            let young = mtime_sec(&d)
                .map(|m| time_now() - m < SESSION_HOLD_GRACE_SEC)
                .unwrap_or(false);
            if young {
                continue;
            }
        }
        if !prune_stale_slot(&d) {
            continue;
        }
        push_info(
            ctx,
            warn,
            Diagnostic::operational_warning_details(
                "cleaned a stale shared session lock",
                vec![("path".to_string(), d.display().to_string())],
            ),
        );
    }
}

fn count_fresh_readers(ctx: &impl CommandContext) -> usize {
    let r = session_readers_parent(ctx);
    if !r.is_dir() {
        return 0;
    }
    let mut n = 0;
    if let Ok(entries) = std::fs::read_dir(&r) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let d = entry.path();
            if !d.is_dir() {
                continue;
            }
            if holder_fresh(&d) {
                n += 1;
            }
        }
    }
    n
}

fn sleep_poll() {
    std::thread::sleep(Duration::from_secs_f64(SESSION_POLL_SEC));
}

fn timeout_seconds(max_spin: u32) -> i64 {
    (max_spin as f64 * SESSION_POLL_SEC).round() as i64
}

pub fn acquire_exclusive_with_limit(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
    max_spin: u32,
) -> Result<SessionExclusiveHold, SessionLockTimeout> {
    maybe_migrate_legacy_session_locks(ctx);
    let root = session_locks_root(ctx);
    let exc = session_exclusive_slot(ctx);
    let rp = session_readers_parent(ctx);
    let _ = std::fs::create_dir_all(&root);
    let _ = std::fs::create_dir_all(&rp);

    let mut spins = 0u32;
    loop {
        spins += 1;
        if spins > max_spin {
            return Err(SessionLockTimeout {
                diag: Diagnostic::system_error_details(
                    "timed out waiting for the exclusive session lock, try again later",
                    vec![(
                        "waited_s".to_string(),
                        timeout_seconds(max_spin).to_string(),
                    )],
                ),
                warnings: std::mem::take(warn),
            });
        }

        prune_stale_exclusive(ctx, warn);
        prune_stale_readers(ctx, warn);

        if exclusive_fresh_present(ctx) {
            sleep_poll();
            continue;
        }
        while count_fresh_readers(ctx) > 0 {
            sleep_poll();
        }
        for _ in 0..40 {
            if count_fresh_readers(ctx) != 0 {
                break;
            }
            std::thread::sleep(Duration::from_secs_f64(0.002));
        }
        if count_fresh_readers(ctx) > 0 {
            continue;
        }

        if !session_try_mkdir(&exc) {
            sleep_poll();
            continue;
        }
        let token = new_token();
        if !session_write_holder(&exc, &token) {
            remove_slot_if_owned(&exc, &token);
            sleep_poll();
            continue;
        }

        if count_fresh_readers(ctx) > 0 {
            remove_slot_if_owned(&exc, &token);
            sleep_poll();
            continue;
        }
        if holder_token(&exc).as_deref() != Some(&token) {
            remove_slot_if_owned(&exc, &token);
            sleep_poll();
            continue;
        }
        return Ok(SessionExclusiveHold {
            _lease: new_lease(ctx, exc, token, true),
        });
    }
}

pub fn acquire_exclusive(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
) -> Result<SessionExclusiveHold, SessionLockTimeout> {
    acquire_exclusive_with_limit(ctx, warn, SESSION_LOCK_MAX_SPIN)
}

pub fn acquire_shared_with_limit(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
    max_spin: u32,
) -> Result<SessionSharedHold, SessionLockTimeout> {
    maybe_migrate_legacy_session_locks(ctx);
    let root = session_locks_root(ctx);
    let rp = session_readers_parent(ctx);
    let _ = std::fs::create_dir_all(&root);
    let _ = std::fs::create_dir_all(&rp);

    let mut spins = 0u32;
    loop {
        spins += 1;
        if spins > max_spin {
            return Err(SessionLockTimeout {
                diag: Diagnostic::system_error_details(
                    "timed out waiting for the shared session lock, try again later",
                    vec![(
                        "waited_s".to_string(),
                        timeout_seconds(max_spin).to_string(),
                    )],
                ),
                warnings: std::mem::take(warn),
            });
        }

        prune_stale_exclusive(ctx, warn);

        if exclusive_fresh_present(ctx) {
            sleep_poll();
            continue;
        }

        let sid = new_token();
        let slot = rp.join(sid);
        if !session_try_mkdir(&slot) {
            continue;
        }
        let token = new_token();
        if !session_write_holder(&slot, &token) {
            remove_slot_if_owned(&slot, &token);
            continue;
        }

        if exclusive_fresh_present(ctx) {
            remove_slot_if_owned(&slot, &token);
            sleep_poll();
            continue;
        }
        if holder_token(&slot).as_deref() != Some(&token) {
            remove_slot_if_owned(&slot, &token);
            sleep_poll();
            continue;
        }
        return Ok(SessionSharedHold {
            _lease: new_lease(ctx, slot, token, false),
        });
    }
}

pub fn acquire_shared(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
) -> Result<SessionSharedHold, SessionLockTimeout> {
    acquire_shared_with_limit(ctx, warn, SESSION_LOCK_MAX_SPIN)
}

pub fn release_exclusive(h: SessionExclusiveHold) {
    drop(h);
}

pub fn release_shared(h: SessionSharedHold) {
    drop(h);
}

pub fn with_session_exclusive<F: FnOnce() -> OpResult>(
    ctx: &impl CommandContext,
    f: F,
) -> Result<(OpResult, Vec<Diagnostic>), SessionLockTimeout> {
    let mut warn = Vec::new();
    let h = acquire_exclusive(ctx, &mut warn)?;
    let r = f();
    release_exclusive(h);
    Ok((r, warn))
}

pub fn with_session_exclusive_many<F: FnOnce() -> OpResult>(
    contexts: &[CliCtx],
    f: F,
) -> Result<(OpResult, Vec<Diagnostic>), SessionLockTimeout> {
    let ordered = ordered_contexts(contexts);
    let mut warnings = Vec::new();
    let mut holds = Vec::new();
    for ctx in &ordered {
        holds.push(acquire_exclusive(ctx, &mut warnings)?);
    }
    let result = f();
    drop(holds);
    Ok((result, warnings))
}

fn canonical_context_key(ctx: &impl CommandContext) -> String {
    let path = std::fs::canonicalize(ctx.root())
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|_| abspath(ctx.root()));
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path
    }
}

fn ordered_contexts(contexts: &[CliCtx]) -> Vec<CliCtx> {
    let mut ordered = contexts.to_vec();
    ordered.sort_by_key(canonical_context_key);
    ordered.dedup_by(|left, right| canonical_context_key(left) == canonical_context_key(right));
    ordered
}

pub fn with_session_shared<F: FnOnce() -> OpResult>(
    ctx: &impl CommandContext,
    f: F,
) -> Result<(OpResult, Vec<Diagnostic>), SessionLockTimeout> {
    let mut warn = Vec::new();
    let h = acquire_shared(ctx, &mut warn)?;
    let r = f();
    release_shared(h);
    Ok((r, warn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn context(tag: &str) -> CliCtx {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("grove-lock-{tag}-{nonce}"));
        std::fs::create_dir_all(&root).unwrap();
        CliCtx::new(root.to_string_lossy().into_owned())
    }

    #[test]
    fn multi_project_contexts_are_canonical_and_deduplicated() {
        let alpha = CliCtx::new("alpha".to_string());
        let zeta = CliCtx::new("zeta".to_string());
        let ordered = ordered_contexts(&[zeta, alpha.clone(), alpha]);
        assert_eq!(ordered.len(), 2);
        assert!(canonical_context_key(&ordered[0]) < canonical_context_key(&ordered[1]));
    }

    #[test]
    fn active_lock_is_never_pruned_as_stale() {
        let ctx = context("active");
        let mut warnings = Vec::new();
        let hold = acquire_exclusive(&ctx, &mut warnings).unwrap();
        let slot = session_exclusive_slot(&ctx);
        assert!(!prune_stale_slot(&slot));
        assert!(slot.is_dir());
        drop(hold);
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }

    #[test]
    fn old_guard_drop_does_not_remove_new_owner_slot() {
        let ctx = context("ownership");
        let mut warnings = Vec::new();
        let old = acquire_exclusive(&ctx, &mut warnings).unwrap();
        let slot = session_exclusive_slot(&ctx);
        let moved = session_locks_root(&ctx).join("old-owner");
        std::fs::rename(&slot, &moved).unwrap();
        std::fs::create_dir(&slot).unwrap();
        let replacement_token = new_token();
        assert!(session_write_holder(&slot, &replacement_token));
        drop(old);
        assert_eq!(
            holder_token(&slot).as_deref(),
            Some(replacement_token.as_str())
        );
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }

    #[test]
    fn expired_owner_is_fenced_after_cross_process_replacement() {
        let ctx = context("cross-process");
        let mut warnings = Vec::new();
        let old = acquire_exclusive(&ctx, &mut warnings).unwrap();
        let slot = session_exclusive_slot(&ctx);
        let old_token = old._lease.token.clone();
        active_tokens().lock().unwrap().remove(&old_token);
        let holder = session_holder(&slot);
        std::fs::File::options()
            .write(true)
            .open(&holder)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        assert!(prune_stale_slot(&slot));
        std::fs::create_dir(&slot).unwrap();
        let replacement_token = new_token();
        assert!(session_write_holder(&slot, &replacement_token));
        let result = with_session_locks_enabled(|| ensure_exclusive_ownership(&ctx));
        assert!(result.is_err());
        drop(old);
        assert_eq!(
            holder_token(&slot).as_deref(),
            Some(replacement_token.as_str())
        );
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }

    #[test]
    fn renewal_failure_fences_the_original_owner() {
        let ctx = context("renewal-failure");
        let mut warnings = Vec::new();
        let hold = acquire_exclusive(&ctx, &mut warnings).unwrap();
        std::fs::remove_file(session_holder(&hold._lease.dir)).unwrap();
        assert!(!renew_or_lose(
            &hold._lease.dir,
            &hold._lease.token,
            &hold._lease._lost,
        ));
        let result = with_session_locks_enabled(|| ensure_exclusive_ownership(&ctx));
        assert!(result.is_err());
        drop(hold);
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}
