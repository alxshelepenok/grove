use crate::transaction_context::TransactionContext;

pub trait CommandContext: TransactionContext {
    fn root(&self) -> &str;

    fn quiet(&self) -> bool;

    fn json(&self) -> bool;

    fn no_render(&self) -> bool;

    fn project_location(&self) -> crate::project_location::ProjectLocation {
        crate::project_location::ProjectLocation::new(self.root().to_string())
    }

    fn lockpath(&self) -> std::path::PathBuf {
        self.project_location().lockpath()
    }

    fn indexpath(&self) -> std::path::PathBuf {
        self.project_location().indexpath()
    }

    fn glossarypath(&self) -> std::path::PathBuf {
        self.project_location().glossarypath()
    }

    fn journalpath(&self) -> std::path::PathBuf {
        self.project_location().journalpath()
    }
}
