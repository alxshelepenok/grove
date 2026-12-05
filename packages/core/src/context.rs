use crate::execution_context::CommandContext;
use crate::project_location::ProjectLocation;
use crate::transaction_context::TransactionContext;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct CliCtx {
    pub root: String,
    pub quiet: bool,
    pub json: bool,
    pub no_render: bool,
}

impl CliCtx {
    pub fn new(root: String) -> CliCtx {
        CliCtx {
            root,
            quiet: false,
            json: false,
            no_render: false,
        }
    }

    pub fn devdir(&self) -> PathBuf {
        ProjectLocation::new(self.root.clone()).devdir()
    }

    pub fn lockpath(&self) -> PathBuf {
        ProjectLocation::new(self.root.clone()).lockpath()
    }

    pub fn indexpath(&self) -> PathBuf {
        ProjectLocation::new(self.root.clone()).indexpath()
    }

    pub fn glossarypath(&self) -> PathBuf {
        ProjectLocation::new(self.root.clone()).glossarypath()
    }

    pub fn journalpath(&self) -> PathBuf {
        ProjectLocation::new(self.root.clone()).journalpath()
    }
}

impl CommandContext for CliCtx {
    fn root(&self) -> &str {
        &self.root
    }

    fn quiet(&self) -> bool {
        self.quiet
    }

    fn json(&self) -> bool {
        self.json
    }

    fn no_render(&self) -> bool {
        self.no_render
    }
}

impl TransactionContext for CliCtx {
    fn devdir(&self) -> PathBuf {
        CliCtx::devdir(self)
    }

    fn ensure_exclusive_ownership(&self) -> Result<(), crate::Diagnostic> {
        crate::session_lock::ensure_exclusive_ownership(self)
    }
}
