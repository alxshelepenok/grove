use crate::diagnostic::Diagnostic;
use std::path::PathBuf;

pub trait TransactionContext {
    fn devdir(&self) -> PathBuf;

    fn ensure_exclusive_ownership(&self) -> Result<(), Diagnostic>;
}
