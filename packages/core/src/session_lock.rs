use crate::diagnostic::Diagnostic;
use crate::execution_context::CommandContext;
use crate::ops::OpResult;
use crate::times::utc_stamp_second;
use crate::{abspath, CliCtx};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

#[path = "session_lock_prune.rs"]
mod session_lock_prune;

use session_lock_prune::{
    create_exclusive_slot, create_shared_slot, holder_age_sec, holder_fresh, holder_racing_grace,
    mtime_sec, new_token, ownership_matches, prune_stale_slot, reconcile_tombs,
    remove_slot_if_owned, renew_holder, time_now, LeaseMutationError, OwnedSlotGuard, PruneOutcome,
    SlotIdentity,
};
#[cfg(test)]
use session_lock_prune::{
    holder_metadata, holder_owned, prune_stale_slot_with_strategy, renew_holder_with_strategy,
    write_holder_contents, LeaseMutationGuard, PausedLeaseMutation, ReconciliationOutcome,
    TOMBS_PER_RECONCILIATION,
};

pub const SESSION_POLL_SEC: f64 = 0.05;
pub const SESSION_STALE_SEC: f64 = 60.0;
pub const SESSION_HOLD_GRACE_SEC: f64 = 2.0;
pub const SESSION_LOCK_MAX_SPIN: u32 = 6000;

static ACTIVE_TOKENS: OnceLock<Mutex<HashSet<(String, SlotIdentity)>>> = OnceLock::new();

thread_local! {
    static SESSION_LOCKS_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EXCLUSIVE_FENCES: std::cell::RefCell<Vec<LeaseFence>> = const { std::cell::RefCell::new(Vec::new()) };
    static SHARED_FENCES: std::cell::RefCell<Vec<LeaseFence>> = const { std::cell::RefCell::new(Vec::new()) };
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
    lock_root: PathBuf,
    dir: PathBuf,
    token: String,
    identity: SlotIdentity,
    stop: Arc<AtomicBool>,
    _lost: Arc<AtomicBool>,
    renewal: Option<JoinHandle<()>>,
}

#[derive(Clone, Debug)]
struct LeaseFence {
    root: String,
    dir: PathBuf,
    token: String,
    identity: SlotIdentity,
    lost: Arc<AtomicBool>,
}

trait ExclusiveWaitObserver {
    fn waiting_on_readers(&self, readers: usize);
}

impl ExclusiveWaitObserver for () {
    fn waiting_on_readers(&self, _readers: usize) {}
}

trait LeaseRenewalStrategy {
    fn create_schedule(&self) -> Box<dyn LeaseRenewalSchedule>;
}

trait LeaseRenewalSchedule: Send {
    fn wait(&mut self, stop: &AtomicBool);

    fn renewed(&mut self) {}
}

struct ProductionLeaseRenewal;

struct FixedLeaseRenewalSchedule {
    interval: Duration,
}

impl LeaseRenewalStrategy for ProductionLeaseRenewal {
    fn create_schedule(&self) -> Box<dyn LeaseRenewalSchedule> {
        Box::new(FixedLeaseRenewalSchedule {
            interval: Duration::from_secs(10),
        })
    }
}

impl LeaseRenewalSchedule for FixedLeaseRenewalSchedule {
    fn wait(&mut self, _stop: &AtomicBool) {
        std::thread::park_timeout(self.interval);
    }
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
                .retain(|fence| fence.token != self.token || fence.identity != self.identity);
        });
        SHARED_FENCES.with(|fences| {
            fences
                .borrow_mut()
                .retain(|fence| fence.token != self.token || fence.identity != self.identity);
        });
        active_tokens()
            .lock()
            .unwrap()
            .remove(&(self.token.clone(), self.identity.clone()));
        let _ = remove_slot_if_owned(&self.lock_root, &self.dir, &self.token, &self.identity);
    }
}

fn active_tokens() -> &'static Mutex<HashSet<(String, SlotIdentity)>> {
    ACTIVE_TOKENS.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg(test)]
fn holder_token(dir: &Path) -> Option<String> {
    holder_metadata(dir).map(|metadata| metadata.token)
}

fn holder_active(token: &str, identity: Option<&SlotIdentity>) -> bool {
    let active = active_tokens().lock().unwrap();
    match identity {
        Some(identity) => active.contains(&(token.to_string(), identity.clone())),
        None => active.iter().any(|(active_token, _)| active_token == token),
    }
}

#[derive(Debug)]
pub struct SessionLockTimeout {
    pub diag: Diagnostic,
    pub warnings: Vec<Diagnostic>,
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

fn exclusive_fresh_present(ctx: &impl CommandContext) -> bool {
    let slot = session_exclusive_slot(ctx);
    slot.is_dir() && holder_fresh(&slot)
}

fn exclusive_reserved_present(ctx: &impl CommandContext) -> bool {
    session_exclusive_slot(ctx).is_dir()
}

fn renew_or_lose(
    lock_root: &Path,
    dir: &Path,
    token: &str,
    identity: &SlotIdentity,
    lost: &AtomicBool,
) -> bool {
    let renewed = matches!(renew_holder(lock_root, dir, token, identity), Ok(true));
    if !renewed {
        lost.store(true, Ordering::Release);
    }
    renewed
}

fn new_lease(
    ctx: &impl CommandContext,
    dir: PathBuf,
    token: String,
    identity: SlotIdentity,
    exclusive: bool,
    renewal_strategy: &dyn LeaseRenewalStrategy,
) -> SessionLease {
    active_tokens()
        .lock()
        .unwrap()
        .insert((token.clone(), identity.clone()));
    let stop = Arc::new(AtomicBool::new(false));
    let lost = Arc::new(AtomicBool::new(false));
    let renewal_stop = Arc::clone(&stop);
    let renewal_lost = Arc::clone(&lost);
    let renewal_root = session_locks_root(ctx);
    let renewal_dir = dir.clone();
    let renewal_token = token.clone();
    let renewal_identity = identity.clone();
    let mut renewal_schedule = renewal_strategy.create_schedule();
    let renewal = std::thread::spawn(move || {
        while !renewal_stop.load(Ordering::Acquire) {
            renewal_schedule.wait(&renewal_stop);
            if renewal_stop.load(Ordering::Acquire) {
                break;
            }
            if !renew_or_lose(
                &renewal_root,
                &renewal_dir,
                &renewal_token,
                &renewal_identity,
                &renewal_lost,
            ) {
                break;
            }
            renewal_schedule.renewed();
        }
    });
    if exclusive {
        EXCLUSIVE_FENCES.with(|fences| {
            fences.borrow_mut().push(LeaseFence {
                root: canonical_context_key(ctx),
                dir: dir.clone(),
                token: token.clone(),
                identity: identity.clone(),
                lost: Arc::clone(&lost),
            });
        });
    } else {
        SHARED_FENCES.with(|fences| {
            fences.borrow_mut().push(LeaseFence {
                root: canonical_context_key(ctx),
                dir: dir.clone(),
                token: token.clone(),
                identity: identity.clone(),
                lost: Arc::clone(&lost),
            });
        });
    }
    SessionLease {
        lock_root: session_locks_root(ctx),
        dir,
        token,
        identity,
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
        let ownership = ownership_matches(
            &session_locks_root(ctx),
            &fence.dir,
            &fence.token,
            &fence.identity,
        );
        if fence.lost.load(Ordering::Acquire) || ownership != Ok(true) {
            fence.lost.store(true, Ordering::Release);
            let mut details = vec![("path".to_string(), fence.dir.display().to_string())];
            if let Err(error) = ownership {
                details.push(("reason".to_string(), error.to_string()));
            }
            return Err(Diagnostic::system_error_details(
                "exclusive session lock ownership was lost",
                details,
            ));
        }
        Ok(())
    })
}

pub fn ensure_shared_ownership(ctx: &impl CommandContext) -> Result<(), Diagnostic> {
    if !session_locks_enabled() {
        return Ok(());
    }
    let root = canonical_context_key(ctx);
    SHARED_FENCES.with(|fences| {
        let fences = fences.borrow();
        let fence = fences
            .iter()
            .find(|fence| fence.root == root)
            .ok_or_else(|| {
                Diagnostic::system_error("shared session lock ownership is unavailable")
            })?;
        let expected_parent = session_readers_parent(ctx);
        let ownership = ownership_matches(
            &session_locks_root(ctx),
            &fence.dir,
            &fence.token,
            &fence.identity,
        );
        if fence.lost.load(Ordering::Acquire)
            || fence.dir.parent() != Some(expected_parent.as_path())
            || ownership != Ok(true)
        {
            fence.lost.store(true, Ordering::Release);
            let mut details = vec![("path".to_string(), fence.dir.display().to_string())];
            if let Err(error) = ownership {
                details.push(("reason".to_string(), error.to_string()));
            }
            return Err(Diagnostic::system_error_details(
                "shared session lock ownership was lost",
                details,
            ));
        }
        Ok(())
    })
}

fn push_info(ctx: &impl CommandContext, warn: &mut Vec<Diagnostic>, d: Diagnostic) {
    if !ctx.quiet() {
        warn.push(d);
    }
}

fn prune_stale_exclusive(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
) -> Result<(), LeaseMutationError> {
    let root = session_locks_root(ctx);
    let readers = session_readers_parent(ctx);
    let _ = reconcile_tombs(&root, &readers)?;
    let slot = session_exclusive_slot(ctx);
    if !slot.is_dir() {
        return Ok(());
    }
    if holder_fresh(&slot) {
        return Ok(());
    }
    if holder_racing_grace(&slot) {
        return Ok(());
    }
    if holder_age_sec(&slot).is_none() {
        let young = mtime_sec(&slot)
            .map(|m| time_now() - m < SESSION_HOLD_GRACE_SEC)
            .unwrap_or(false);
        if young {
            return Ok(());
        }
    }
    if prune_stale_slot(&root, &slot)? != PruneOutcome::Removed {
        return Ok(());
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
    Ok(())
}

fn prune_stale_readers(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
) -> Result<(), LeaseMutationError> {
    let r = session_readers_parent(ctx);
    if !r.is_dir() {
        return Ok(());
    }
    let entries = match std::fs::read_dir(&r) {
        Ok(e) => e,
        Err(_) => return Ok(()),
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
        if prune_stale_slot(&session_locks_root(ctx), &d)? != PruneOutcome::Removed {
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
    Ok(())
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

fn exclusive_timeout(
    warn: &mut Vec<Diagnostic>,
    max_spin: u32,
) -> Result<SessionExclusiveHold, SessionLockTimeout> {
    Err(SessionLockTimeout {
        diag: Diagnostic::system_error_details(
            "timed out waiting for the exclusive session lock, try again later",
            vec![(
                "waited_s".to_string(),
                timeout_seconds(max_spin).to_string(),
            )],
        ),
        warnings: std::mem::take(warn),
    })
}

fn mutation_lock_failure(
    warn: &mut Vec<Diagnostic>,
    reason: impl std::fmt::Display,
) -> SessionLockTimeout {
    SessionLockTimeout {
        diag: Diagnostic::system_error_details(
            "session lease mutation lock could not be acquired",
            vec![("reason".to_string(), reason.to_string())],
        ),
        warnings: std::mem::take(warn),
    }
}

pub fn acquire_exclusive_with_limit(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
    max_spin: u32,
) -> Result<SessionExclusiveHold, SessionLockTimeout> {
    acquire_exclusive_with_strategies(ctx, warn, max_spin, &(), &ProductionLeaseRenewal)
}

#[cfg(test)]
fn acquire_exclusive_with_observer(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
    max_spin: u32,
    observer: &dyn ExclusiveWaitObserver,
) -> Result<SessionExclusiveHold, SessionLockTimeout> {
    acquire_exclusive_with_strategies(ctx, warn, max_spin, observer, &ProductionLeaseRenewal)
}

fn acquire_exclusive_with_strategies(
    ctx: &impl CommandContext,
    warn: &mut Vec<Diagnostic>,
    max_spin: u32,
    observer: &dyn ExclusiveWaitObserver,
    renewal_strategy: &dyn LeaseRenewalStrategy,
) -> Result<SessionExclusiveHold, SessionLockTimeout> {
    maybe_migrate_legacy_session_locks(ctx);
    let root = session_locks_root(ctx);
    let exc = session_exclusive_slot(ctx);
    let rp = session_readers_parent(ctx);
    let _ = std::fs::create_dir_all(&root);
    let _ = std::fs::create_dir_all(&rp);

    let mut spins = 0u32;
    'reserve: loop {
        spins += 1;
        if spins > max_spin {
            return exclusive_timeout(warn, max_spin);
        }

        if let Err(error) = prune_stale_exclusive(ctx, warn) {
            return Err(mutation_lock_failure(warn, error));
        }

        if exclusive_fresh_present(ctx) {
            sleep_poll();
            continue;
        }

        let token = new_token();
        let identity = SlotIdentity::new();
        match create_exclusive_slot(&root, &exc, &token, &identity) {
            Ok(true) => {}
            Ok(false) => {
                sleep_poll();
                continue;
            }
            Err(error) => return Err(mutation_lock_failure(warn, error)),
        }
        let mut reservation =
            OwnedSlotGuard::new(root.clone(), exc.clone(), token.clone(), identity.clone());
        let hold = SessionExclusiveHold {
            _lease: new_lease(ctx, exc.clone(), token, identity, true, renewal_strategy),
        };
        reservation.disarm();

        loop {
            if let Err(error) = prune_stale_readers(ctx, warn) {
                drop(hold);
                return Err(mutation_lock_failure(warn, error));
            }
            let readers = count_fresh_readers(ctx);
            if readers == 0 {
                match ownership_matches(
                    &hold._lease.lock_root,
                    &hold._lease.dir,
                    &hold._lease.token,
                    &hold._lease.identity,
                ) {
                    Ok(true) => return Ok(hold),
                    Ok(false) => {}
                    Err(error) => {
                        drop(hold);
                        return Err(mutation_lock_failure(warn, error));
                    }
                }
                drop(hold);
                continue 'reserve;
            }
            observer.waiting_on_readers(readers);
            spins += 1;
            if spins > max_spin {
                drop(hold);
                return exclusive_timeout(warn, max_spin);
            }
            match ownership_matches(
                &hold._lease.lock_root,
                &hold._lease.dir,
                &hold._lease.token,
                &hold._lease.identity,
            ) {
                Ok(true) => {}
                Ok(false) => {
                    drop(hold);
                    continue 'reserve;
                }
                Err(error) => {
                    drop(hold);
                    return Err(mutation_lock_failure(warn, error));
                }
            }
            sleep_poll();
        }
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

        if let Err(error) = prune_stale_exclusive(ctx, warn) {
            return Err(mutation_lock_failure(warn, error));
        }

        if exclusive_reserved_present(ctx) {
            sleep_poll();
            continue;
        }

        let sid = new_token();
        let slot = rp.join(sid);
        let token = new_token();
        let identity = SlotIdentity::new();
        match create_shared_slot(
            &root,
            &session_exclusive_slot(ctx),
            &slot,
            &token,
            &identity,
        ) {
            Ok(true) => {}
            Ok(false) => {
                sleep_poll();
                continue;
            }
            Err(error) => return Err(mutation_lock_failure(warn, error)),
        }
        return Ok(SessionSharedHold {
            _lease: new_lease(ctx, slot, token, identity, false, &ProductionLeaseRenewal),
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
    if let Err(diagnostic) = ensure_shared_ownership(ctx) {
        release_shared(h);
        return Ok((OpResult::fail_diag(crate::ops::EXIT_ERR, diagnostic), warn));
    }
    let mut result = f();
    if let Err(diagnostic) = ensure_shared_ownership(ctx) {
        result = OpResult::fail_diag(crate::ops::EXIT_ERR, diagnostic);
    }
    release_shared(h);
    Ok((result, warn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct ParkedWaitObserver {
        sender: Mutex<Option<mpsc::Sender<usize>>>,
        resume: Mutex<mpsc::Receiver<()>>,
        cancelled: Arc<AtomicBool>,
    }

    impl ExclusiveWaitObserver for ParkedWaitObserver {
        fn waiting_on_readers(&self, readers: usize) {
            if let Some(sender) = self.sender.lock().unwrap().take() {
                sender.send(readers).unwrap();
                let resume = self.resume.lock().unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                loop {
                    if self.cancelled.load(Ordering::Acquire) {
                        return;
                    }
                    match resume.recv_timeout(Duration::from_millis(10)) {
                        Ok(()) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "timed out waiting to resume exclusive waiter"
                            );
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            panic!("exclusive waiter resume channel disconnected");
                        }
                    }
                }
            }
        }
    }

    struct TestThread<T> {
        result: mpsc::Receiver<T>,
        handle: Option<JoinHandle<()>>,
        cancelled: Arc<AtomicBool>,
    }

    impl<T: Send + 'static> TestThread<T> {
        fn spawn(f: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static) -> Self {
            let (sender, result) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let worker_cancelled = Arc::clone(&cancelled);
            let handle = std::thread::spawn(move || {
                let value = f(worker_cancelled);
                sender.send(value).unwrap();
            });
            Self {
                result,
                handle: Some(handle),
                cancelled,
            }
        }

        fn finish(mut self, phase: &str) -> T {
            let value = self
                .result
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|error| panic!("timed out waiting for {phase}: {error}"));
            let handle = self.handle.take().unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !handle.is_finished() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "timed out joining {phase}"
                );
                std::thread::yield_now();
            }
            handle.join().unwrap();
            value
        }
    }

    impl<T> Drop for TestThread<T> {
        fn drop(&mut self) {
            if let Some(handle) = self.handle.take() {
                self.cancelled.store(true, Ordering::Release);
                handle.thread().unpark();
                let deadline = std::time::Instant::now() + Duration::from_secs(7);
                while !handle.is_finished() && std::time::Instant::now() < deadline {
                    std::thread::yield_now();
                }
                if !handle.is_finished() {
                    std::process::abort();
                }
                let _ = handle.join();
            }
        }
    }

    struct ControlledLeaseRenewal {
        start: Mutex<Option<mpsc::Receiver<()>>>,
        completed: Mutex<Option<mpsc::Sender<()>>>,
    }

    struct ControlledLeaseRenewalSchedule {
        start: Option<mpsc::Receiver<()>>,
        completed: Option<mpsc::Sender<()>>,
    }

    impl LeaseRenewalStrategy for ControlledLeaseRenewal {
        fn create_schedule(&self) -> Box<dyn LeaseRenewalSchedule> {
            Box::new(ControlledLeaseRenewalSchedule {
                start: self.start.lock().unwrap().take(),
                completed: self.completed.lock().unwrap().take(),
            })
        }
    }

    impl LeaseRenewalSchedule for ControlledLeaseRenewalSchedule {
        fn wait(&mut self, stop: &AtomicBool) {
            let Some(start) = self.start.take() else {
                std::thread::park_timeout(Duration::from_secs(60));
                return;
            };
            while !stop.load(Ordering::Acquire) {
                match start.recv_timeout(Duration::from_millis(10)) {
                    Ok(()) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        }

        fn renewed(&mut self) {
            if let Some(completed) = self.completed.take() {
                completed.send(()).unwrap();
            }
        }
    }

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
    fn exclusive_wait_observer_reports_reader_before_acquisition() {
        let ctx = context("exclusive-wait-observer");
        std::fs::create_dir_all(ctx.devdir()).unwrap();
        let mut shared_warnings = Vec::new();
        let shared = acquire_shared(&ctx, &mut shared_warnings).unwrap();
        let (waiting_sender, waiting_receiver) = mpsc::channel();
        let (resume_sender, resume_receiver) = mpsc::channel();
        let (acquired_sender, acquired_receiver) = mpsc::channel();
        let writer_ctx = ctx.clone();
        let publication = ctx.devdir().join("observer-publication");
        let writer_publication = publication.clone();
        let writer = TestThread::spawn(move |cancelled| {
            let observer = ParkedWaitObserver {
                sender: Mutex::new(Some(waiting_sender)),
                resume: Mutex::new(resume_receiver),
                cancelled,
            };
            let mut warnings = Vec::new();
            let hold = acquire_exclusive_with_observer(&writer_ctx, &mut warnings, 100, &observer)
                .unwrap();
            acquired_sender.send(()).unwrap();
            std::fs::write(writer_publication, b"published").unwrap();
            release_exclusive(hold);
        });

        assert_eq!(
            waiting_receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("timed out waiting for exclusive writer reader observation"),
            1
        );
        let exclusive_slot = session_exclusive_slot(&ctx);
        let reserved = holder_metadata(&exclusive_slot).unwrap();
        assert!(!publication.exists());
        let mut contended_warnings = Vec::new();
        let failure = acquire_shared_with_limit(&ctx, &mut contended_warnings, 3).unwrap_err();
        assert_eq!(
            failure.diag.issue,
            "timed out waiting for the shared session lock, try again later"
        );
        assert_eq!(holder_metadata(&exclusive_slot), Some(reserved));
        assert_eq!(count_fresh_readers(&ctx), 1);
        assert!(!publication.exists());
        release_shared(shared);
        resume_sender.send(()).unwrap();
        acquired_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for exclusive writer acquisition");
        writer.finish("exclusive writer completion");
        assert_eq!(std::fs::read(publication).unwrap(), b"published");
        assert!(!exclusive_slot.exists());
        let mut acquired_warnings = Vec::new();
        let reader = acquire_shared_with_limit(&ctx, &mut acquired_warnings, 3).unwrap();
        assert_eq!(count_fresh_readers(&ctx), 1);
        release_shared(reader);
        assert_eq!(count_fresh_readers(&ctx), 0);
    }

    #[test]
    fn reserved_writer_renews_while_waiting_for_reader() {
        let ctx = context("reserved-writer-renewal");
        std::fs::create_dir_all(ctx.devdir()).unwrap();
        let mut shared_warnings = Vec::new();
        let shared = acquire_shared(&ctx, &mut shared_warnings).unwrap();
        let (waiting_sender, waiting_receiver) = mpsc::channel();
        let (resume_sender, resume_receiver) = mpsc::channel();
        let (renewal_start_sender, renewal_start_receiver) = mpsc::channel();
        let (renewal_completed_sender, renewal_completed_receiver) = mpsc::channel();
        let (acquired_sender, acquired_receiver) = mpsc::channel();
        let writer_ctx = ctx.clone();
        let writer = TestThread::spawn(move |cancelled| {
            let observer = ParkedWaitObserver {
                sender: Mutex::new(Some(waiting_sender)),
                resume: Mutex::new(resume_receiver),
                cancelled,
            };
            let renewal = ControlledLeaseRenewal {
                start: Mutex::new(Some(renewal_start_receiver)),
                completed: Mutex::new(Some(renewal_completed_sender)),
            };
            let mut warnings = Vec::new();
            let hold = acquire_exclusive_with_strategies(
                &writer_ctx,
                &mut warnings,
                100,
                &observer,
                &renewal,
            )
            .unwrap();
            acquired_sender.send(()).unwrap();
            release_exclusive(hold);
        });

        waiting_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for reserved writer reader observation");
        let reserved_slot = session_exclusive_slot(&ctx);
        let holder = session_holder(&reserved_slot);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&holder)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        let stale_modified = std::fs::metadata(&holder).unwrap().modified().unwrap();
        renewal_start_sender.send(()).unwrap();
        renewal_completed_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for controlled lease renewal");
        let renewed_modified = std::fs::metadata(&holder).unwrap().modified().unwrap();
        assert!(renewed_modified > stale_modified);
        let reserved = holder_metadata(&reserved_slot).unwrap();
        let reserved_identity = reserved.identity.clone().unwrap();
        let mutation = LeaseMutationGuard::acquire(&session_locks_root(&ctx)).unwrap();
        let renewal_started = std::time::Instant::now();
        assert_eq!(
            renew_holder(
                &session_locks_root(&ctx),
                &reserved_slot,
                &reserved.token,
                &reserved_identity,
            ),
            Err(LeaseMutationError::Contended)
        );
        assert!(renewal_started.elapsed() < Duration::from_millis(300));
        assert_eq!(holder_metadata(&reserved_slot), Some(reserved));
        assert!(acquired_receiver.try_recv().is_err());
        drop(mutation);
        release_shared(shared);
        resume_sender.send(()).unwrap();
        acquired_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for renewed writer acquisition");
        writer.finish("reserved writer completion");
    }

    #[test]
    fn reserved_writer_timeout_removes_only_its_slot() {
        let ctx = context("reserved-writer-timeout");
        std::fs::create_dir_all(ctx.devdir()).unwrap();
        let mut shared_warnings = Vec::new();
        let shared = acquire_shared(&ctx, &mut shared_warnings).unwrap();
        let mut writer_warnings = Vec::new();
        let started = std::time::Instant::now();
        let failure = acquire_exclusive_with_limit(&ctx, &mut writer_warnings, 3).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(
            failure.diag.issue,
            "timed out waiting for the exclusive session lock, try again later"
        );
        assert!(!session_exclusive_slot(&ctx).exists());
        assert_eq!(count_fresh_readers(&ctx), 1);
        release_shared(shared);
    }

    #[test]
    fn exclusive_contenders_wait_for_reserved_writer() {
        let ctx = context("reserved-writer-contenders");
        std::fs::create_dir_all(ctx.devdir()).unwrap();
        let mut shared_warnings = Vec::new();
        let shared = acquire_shared(&ctx, &mut shared_warnings).unwrap();
        let (waiting_sender, waiting_receiver) = mpsc::channel();
        let (first_acquired_sender, first_acquired_receiver) = mpsc::channel();
        let (release_first_sender, release_first_receiver) = mpsc::channel();
        let first_ctx = ctx.clone();
        let (resume_first_sender, resume_first_receiver) = mpsc::channel();
        let first = TestThread::spawn(move |cancelled| {
            let observer = ParkedWaitObserver {
                sender: Mutex::new(Some(waiting_sender)),
                resume: Mutex::new(resume_first_receiver),
                cancelled,
            };
            let mut warnings = Vec::new();
            let hold =
                acquire_exclusive_with_observer(&first_ctx, &mut warnings, 100, &observer).unwrap();
            first_acquired_sender.send(()).unwrap();
            release_first_receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("timed out waiting to release first exclusive contender");
            release_exclusive(hold);
        });
        waiting_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for first contender reservation");
        let exclusive_slot = session_exclusive_slot(&ctx);
        let first_holder = holder_metadata(&exclusive_slot).unwrap();
        let mut second_warnings = Vec::new();
        let failure = acquire_exclusive_with_limit(&ctx, &mut second_warnings, 3).unwrap_err();
        assert_eq!(
            failure.diag.issue,
            "timed out waiting for the exclusive session lock, try again later"
        );
        assert_eq!(holder_metadata(&exclusive_slot), Some(first_holder.clone()));
        assert_eq!(count_fresh_readers(&ctx), 1);
        release_shared(shared);
        resume_first_sender.send(()).unwrap();
        first_acquired_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for first contender acquisition");
        assert_eq!(holder_metadata(&exclusive_slot), Some(first_holder));
        release_first_sender.send(()).unwrap();
        first.finish("first exclusive contender completion");
        assert!(!exclusive_slot.exists());
        let mut acquired_warnings = Vec::new();
        let second = acquire_exclusive_with_limit(&ctx, &mut acquired_warnings, 3).unwrap();
        assert!(exclusive_slot.is_dir());
        release_exclusive(second);
        assert!(!exclusive_slot.exists());
    }

    fn stale_slot(tag: &str) -> (PathBuf, PathBuf, String, SlotIdentity) {
        let ctx = context(tag);
        let root = session_locks_root(&ctx);
        let readers = session_readers_parent(&ctx);
        let slot = readers.join("reader");
        std::fs::create_dir_all(&slot).unwrap();
        let token = "serialized-reader".to_string();
        let identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &identity));
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&slot))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();

        (root, slot, token, identity)
    }

    #[test]
    fn renewal_and_prune_orders_complete_after_slow_mutation() {
        let (root, slot, token, identity) = stale_slot("renew-prune-renewal-first");
        let (acquired_sender, acquired_receiver) = mpsc::channel();
        let (release_sender, release_receiver) = mpsc::channel();
        let renewal_root = root.clone();
        let renewal_slot = slot.clone();
        let renewal_token = token.clone();
        let renewal_identity = identity.clone();
        let renewal = TestThread::spawn(move |_| {
            let strategy = PausedLeaseMutation {
                acquired: Mutex::new(Some(acquired_sender)),
                release: Mutex::new(release_receiver),
            };
            renew_holder_with_strategy(
                &strategy,
                &renewal_root,
                &renewal_slot,
                &renewal_token,
                &renewal_identity,
            )
        });
        acquired_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for renewal-first mutation lock");
        let prune_started = std::time::Instant::now();
        assert_eq!(
            prune_stale_slot(&root, &slot),
            Err(LeaseMutationError::Contended)
        );
        assert!(prune_started.elapsed() < Duration::from_millis(300));
        assert!(holder_owned(&slot, &token, &identity));
        release_sender.send(()).unwrap();
        let renewal_result = renewal
            .finish("renewal-first lease mutation completion")
            .unwrap();
        let prune_result = prune_stale_slot(&root, &slot).unwrap();
        assert!(renewal_result);
        assert_eq!(prune_result, PruneOutcome::Preserved);
        assert!(holder_owned(&slot, &token, &identity));

        let (root, slot, token, identity) = stale_slot("renew-prune-prune-first");
        let (acquired_sender, acquired_receiver) = mpsc::channel();
        let (release_sender, release_receiver) = mpsc::channel();
        let prune_root = root.clone();
        let prune_slot = slot.clone();
        let pruner = TestThread::spawn(move |_| {
            let strategy = PausedLeaseMutation {
                acquired: Mutex::new(Some(acquired_sender)),
                release: Mutex::new(release_receiver),
            };
            prune_stale_slot_with_strategy(&strategy, &prune_root, &prune_slot)
        });
        acquired_receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for prune-first mutation lock");
        let renewal_started = std::time::Instant::now();
        assert_eq!(
            renew_holder(&root, &slot, &token, &identity),
            Err(LeaseMutationError::Contended)
        );
        assert!(renewal_started.elapsed() < Duration::from_millis(300));
        assert!(holder_owned(&slot, &token, &identity));
        release_sender.send(()).unwrap();
        let prune_result = pruner
            .finish("prune-first lease mutation completion")
            .unwrap();
        let renewal_result = renew_holder(&root, &slot, &token, &identity).unwrap();
        assert_eq!(prune_result, PruneOutcome::Removed);
        assert!(!renewal_result);
        assert!(!slot.exists());
    }

    #[test]
    fn replacement_blocked_restore_tomb_is_later_reconciled() {
        let ctx = context("prune-replacement-race");
        let root = session_locks_root(&ctx);
        let parent = session_readers_parent(&ctx);
        let slot = parent.join("reader");
        std::fs::create_dir_all(&slot).unwrap();
        let token = "matching-reader".to_string();
        let original_identity = SlotIdentity::new();
        let replacement_identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &original_identity));
        let tomb = parent.join(format!(".stale-reader-{}", original_identity.as_str()));
        std::fs::rename(&slot, &tomb).unwrap();
        std::fs::create_dir(&slot).unwrap();
        assert!(write_holder_contents(&slot, &token, &replacement_identity,));
        let first = reconcile_tombs(&root, &parent).unwrap();
        assert_eq!(first.removed, 0);
        assert!(tomb.exists());
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&tomb))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        let second = reconcile_tombs(&root, &parent).unwrap();
        assert_eq!(second.removed, 1);
        assert!(!tomb.exists());
        assert!(holder_owned(&slot, &token, &replacement_identity));
    }

    #[test]
    fn shared_fence_detects_lost_flag_token_and_post_dispatch_loss() {
        let ctx = context("shared-fence");
        std::fs::create_dir_all(ctx.devdir()).unwrap();
        with_session_locks_enabled(|| {
            let mut warnings = Vec::new();
            let hold = acquire_shared(&ctx, &mut warnings).unwrap();
            assert!(ensure_shared_ownership(&ctx).is_ok());
            let slot = hold._lease.dir.clone();
            let holder_before = std::fs::read(session_holder(&slot)).unwrap();
            hold._lease._lost.store(true, Ordering::Release);
            let failure = ensure_shared_ownership(&ctx).unwrap_err();
            assert_eq!(failure.issue, "shared session lock ownership was lost");
            assert_eq!(std::fs::read(session_holder(&slot)).unwrap(), holder_before);
            release_shared(hold);
            assert!(!slot.exists());

            let mut warnings = Vec::new();
            let hold = acquire_shared(&ctx, &mut warnings).unwrap();
            let slot = hold._lease.dir.clone();
            std::fs::write(session_holder(&slot), b"replacement\n").unwrap();
            let failure = ensure_shared_ownership(&ctx).unwrap_err();
            assert_eq!(failure.issue, "shared session lock ownership was lost");
            release_shared(hold);
            assert_eq!(
                std::fs::read(session_holder(&slot)).unwrap(),
                b"replacement\n"
            );
            std::fs::remove_file(session_holder(&slot)).unwrap();
            std::fs::remove_dir(&slot).unwrap();

            let renamed_slot = Mutex::new(None);
            let (result, _) = with_session_shared(&ctx, || {
                let slot = SHARED_FENCES.with(|fences| fences.borrow()[0].dir.clone());
                let tomb = slot.with_file_name("renamed-reader");
                std::fs::rename(slot, &tomb).unwrap();
                *renamed_slot.lock().unwrap() = Some(tomb);
                OpResult::ok()
            })
            .unwrap();
            assert_eq!(result.code, crate::ops::EXIT_ERR);
            assert_eq!(result.diags.len(), 1);
            assert_eq!(result.diags[0].code, crate::diagnostic_code::Code::System);
            assert_eq!(
                result.diags[0].issue,
                "shared session lock ownership was lost"
            );
            let renamed_slot = renamed_slot.lock().unwrap().take().unwrap();
            assert!(renamed_slot.is_dir());
            std::fs::remove_file(session_holder(&renamed_slot)).unwrap();
            std::fs::remove_dir(renamed_slot).unwrap();
        });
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
        assert_eq!(
            prune_stale_slot(&session_locks_root(&ctx), &slot).unwrap(),
            PruneOutcome::Preserved
        );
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
        let replacement_token = old._lease.token.clone();
        let replacement_identity = SlotIdentity::new();
        assert!(write_holder_contents(
            &slot,
            &replacement_token,
            &replacement_identity,
        ));
        drop(old);
        assert_eq!(
            holder_token(&slot).as_deref(),
            Some(replacement_token.as_str())
        );
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }

    #[test]
    fn old_owned_slot_guard_does_not_remove_same_token_replacement() {
        let ctx = context("guard-identity");
        let root = session_locks_root(&ctx);
        let slot = session_exclusive_slot(&ctx);
        std::fs::create_dir_all(&slot).unwrap();
        let token = new_token();
        let old_identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &old_identity));
        let guard = OwnedSlotGuard::new(root.clone(), slot.clone(), token.clone(), old_identity);
        let moved = root.join("old-guard-owner");
        std::fs::rename(&slot, moved).unwrap();
        std::fs::create_dir(&slot).unwrap();
        let replacement_identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &replacement_identity,));
        drop(guard);
        assert!(holder_owned(&slot, &token, &replacement_identity));
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }

    #[test]
    fn advisory_lock_open_failure_refuses_slot_creation() {
        let ctx = context("mutation-lock-failure");
        let root = session_locks_root(&ctx);
        std::fs::create_dir_all(root.join(".lease-mutation.lock")).unwrap();
        let mut warnings = Vec::new();
        let failure = acquire_shared_with_limit(&ctx, &mut warnings, 1).unwrap_err();
        assert_eq!(
            failure.diag.issue,
            "session lease mutation lock could not be acquired"
        );
        assert!(session_readers_parent(&ctx)
            .read_dir()
            .unwrap()
            .next()
            .is_none());
        let stale = session_readers_parent(&ctx).join("stale-reader");
        std::fs::create_dir(&stale).unwrap();
        std::fs::write(session_holder(&stale), "legacy\n").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&stale))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        assert!(matches!(
            prune_stale_slot(&root, &stale),
            Err(LeaseMutationError::OsFailure(_))
        ));
        assert!(stale.is_dir());
        let identity = SlotIdentity::new();
        assert!(write_holder_contents(&stale, "legacy", &identity));
        assert!(matches!(
            renew_holder(&root, &stale, "legacy", &identity),
            Err(LeaseMutationError::OsFailure(_))
        ));
    }

    #[test]
    fn legacy_holder_requires_staleness_before_pruning() {
        let ctx = context("legacy-holder");
        let root = session_locks_root(&ctx);
        let slot = session_readers_parent(&ctx).join("legacy-reader");
        std::fs::create_dir_all(&slot).unwrap();
        std::fs::write(
            session_holder(&slot),
            "legacy-token\n123\n2020-01-01T00:00:00Z\n",
        )
        .unwrap();
        assert_eq!(
            prune_stale_slot(&root, &slot).unwrap(),
            PruneOutcome::Preserved
        );
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&slot))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        assert_eq!(
            prune_stale_slot(&root, &slot).unwrap(),
            PruneOutcome::Removed
        );
    }

    #[test]
    fn fresh_tomb_collision_is_preserved_while_stale_owner_is_pruned() {
        let ctx = context("tomb-collision");
        let root = session_locks_root(&ctx);
        let parent = session_readers_parent(&ctx);
        let slot = parent.join("reader");
        std::fs::create_dir_all(&slot).unwrap();
        let token = new_token();
        let identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &identity));
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&slot))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        let tomb = parent.join(format!(".stale-reader-{}", identity.as_str()));
        std::fs::create_dir_all(&tomb).unwrap();
        assert_eq!(
            prune_stale_slot(&root, &slot).unwrap(),
            PruneOutcome::Removed
        );
        assert!(!slot.exists());
        assert!(tomb.is_dir());
    }

    #[test]
    fn stale_exclusive_and_stale_collision_reconcile_before_acquisition() {
        let ctx = context("stale-exclusive-collision");
        let root = session_locks_root(&ctx);
        let readers = session_readers_parent(&ctx);
        std::fs::create_dir_all(&readers).unwrap();
        let slot = session_exclusive_slot(&ctx);
        std::fs::create_dir(&slot).unwrap();
        let token = new_token();
        let identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &identity));
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&slot))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        let tomb = root.join(format!(".stale-exclusive-{}", identity.as_str()));
        std::fs::create_dir(&tomb).unwrap();
        let tomb_identity = SlotIdentity::new();
        assert!(write_holder_contents(&tomb, "abandoned", &tomb_identity));
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&tomb))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        let mut warnings = Vec::new();
        let hold = acquire_exclusive_with_limit(&ctx, &mut warnings, 10).unwrap();
        assert!(!tomb.exists());
        assert!(ownership_matches(
            &root,
            &hold._lease.dir,
            &hold._lease.token,
            &hold._lease.identity,
        )
        .unwrap());
        release_exclusive(hold);
    }

    #[test]
    fn fresh_exclusive_tomb_collision_uses_unique_tomb_and_survives() {
        let ctx = context("fresh-exclusive-collision");
        let root = session_locks_root(&ctx);
        let readers = session_readers_parent(&ctx);
        std::fs::create_dir_all(&readers).unwrap();
        let slot = session_exclusive_slot(&ctx);
        std::fs::create_dir(&slot).unwrap();
        let token = new_token();
        let identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &identity));
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&slot))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        let tomb = root.join(format!(".stale-exclusive-{}", identity.as_str()));
        std::fs::create_dir(&tomb).unwrap();
        let tomb_identity = SlotIdentity::new();
        assert!(write_holder_contents(&tomb, "fresh-tomb", &tomb_identity));
        let mut warnings = Vec::new();
        let hold = acquire_exclusive_with_limit(&ctx, &mut warnings, 10).unwrap();
        assert!(tomb.exists());
        assert!(holder_owned(&tomb, "fresh-tomb", &tomb_identity));
        release_exclusive(hold);
    }

    #[test]
    fn stale_legacy_exclusive_tomb_reconciles_before_acquisition() {
        let ctx = context("legacy-exclusive-tomb");
        let root = session_locks_root(&ctx);
        let readers = session_readers_parent(&ctx);
        std::fs::create_dir_all(&readers).unwrap();
        let tomb = root.join(".stale-exclusive-legacy");
        std::fs::create_dir(&tomb).unwrap();
        std::fs::write(
            session_holder(&tomb),
            "legacy-token\n123\n2020-01-01T00:00:00Z\n",
        )
        .unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(session_holder(&tomb))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        let mut warnings = Vec::new();
        let hold = acquire_exclusive_with_limit(&ctx, &mut warnings, 10).unwrap();
        assert!(!tomb.exists());
        release_exclusive(hold);
    }

    #[test]
    fn tomb_reconciliation_is_bounded_and_repeated_passes_converge() {
        let ctx = context("many-tombs");
        let root = session_locks_root(&ctx);
        let readers = session_readers_parent(&ctx);
        std::fs::create_dir_all(&readers).unwrap();
        let total = TOMBS_PER_RECONCILIATION * 3 + 1;
        for index in 0..total {
            let tomb = root.join(format!(".stale-many-{index:03}"));
            std::fs::create_dir(&tomb).unwrap();
            std::fs::write(session_holder(&tomb), format!("legacy-{index}\n")).unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(session_holder(&tomb))
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_secs(120))
                .unwrap();
        }
        let mut removed = 0;
        while removed < total {
            let outcome: ReconciliationOutcome = reconcile_tombs(&root, &readers).unwrap();
            assert!(outcome.visited <= TOMBS_PER_RECONCILIATION);
            assert!(outcome.removed <= TOMBS_PER_RECONCILIATION);
            assert!(outcome.removed > 0);
            removed += outcome.removed;
        }
        assert_eq!(removed, total);
        assert_eq!(
            std::fs::read_dir(&root)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with(".stale-"))
                .count(),
            0
        );
    }

    #[test]
    fn contended_advisory_operations_return_within_the_bound() {
        let ctx = context("bounded-advisory-contention");
        let root = session_locks_root(&ctx);
        let readers = session_readers_parent(&ctx);
        let slot = readers.join("reader");
        std::fs::create_dir_all(&slot).unwrap();
        let token = new_token();
        let identity = SlotIdentity::new();
        assert!(write_holder_contents(&slot, &token, &identity));
        let guard = LeaseMutationGuard::acquire(&root).unwrap();
        let renewal_started = std::time::Instant::now();
        assert_eq!(
            renew_holder(&root, &slot, &token, &identity),
            Err(LeaseMutationError::Contended)
        );
        assert!(
            renewal_started.elapsed()
                < Duration::from_millis(session_lock_prune::MUTATION_LOCK_TIMEOUT_MS + 250)
        );
        let lost = AtomicBool::new(false);
        assert!(!renew_or_lose(&root, &slot, &token, &identity, &lost));
        assert!(lost.load(Ordering::Acquire));
        let prune_started = std::time::Instant::now();
        assert_eq!(
            prune_stale_slot(&root, &slot),
            Err(LeaseMutationError::Contended)
        );
        assert!(
            prune_started.elapsed()
                < Duration::from_millis(session_lock_prune::MUTATION_LOCK_TIMEOUT_MS + 250)
        );
        drop(guard);
        assert!(slot.exists());
    }

    #[test]
    fn expired_owner_is_fenced_after_cross_process_replacement() {
        let ctx = context("cross-process");
        let mut warnings = Vec::new();
        let old = acquire_exclusive(&ctx, &mut warnings).unwrap();
        let slot = session_exclusive_slot(&ctx);
        let old_token = old._lease.token.clone();
        active_tokens()
            .lock()
            .unwrap()
            .remove(&(old_token, old._lease.identity.clone()));
        let holder = session_holder(&slot);
        std::fs::File::options()
            .write(true)
            .open(&holder)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(120))
            .unwrap();
        assert_eq!(
            prune_stale_slot(&session_locks_root(&ctx), &slot).unwrap(),
            PruneOutcome::Removed
        );
        std::fs::create_dir(&slot).unwrap();
        let replacement_token = new_token();
        let replacement_identity = SlotIdentity::new();
        assert!(write_holder_contents(
            &slot,
            &replacement_token,
            &replacement_identity,
        ));
        let replacement_before = std::fs::read(session_holder(&slot)).unwrap();
        let failure = with_session_locks_enabled(|| ensure_exclusive_ownership(&ctx)).unwrap_err();
        assert_eq!(failure.issue, "exclusive session lock ownership was lost");
        assert_eq!(
            std::fs::read(session_holder(&slot)).unwrap(),
            replacement_before
        );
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
            &hold._lease.lock_root,
            &hold._lease.dir,
            &hold._lease.token,
            &hold._lease.identity,
            &hold._lease._lost,
        ));
        let failure = with_session_locks_enabled(|| ensure_exclusive_ownership(&ctx)).unwrap_err();
        assert_eq!(failure.issue, "exclusive session lock ownership was lost");
        assert!(hold._lease.dir.is_dir());
        assert!(!session_holder(&hold._lease.dir).exists());
        drop(hold);
        std::fs::remove_dir_all(ctx.root()).unwrap();
    }
}
