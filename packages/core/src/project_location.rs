use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ProjectLocation {
    pub root: String,
}

impl ProjectLocation {
    pub fn new(root: String) -> Self {
        Self { root }
    }

    pub fn devdir(&self) -> PathBuf {
        Path::new(&self.root).join(".grove")
    }

    pub fn lockpath(&self) -> PathBuf {
        self.devdir().join("state.lock")
    }

    pub fn indexpath(&self) -> PathBuf {
        self.devdir().join("index.md")
    }

    pub fn glossarypath(&self) -> PathBuf {
        self.devdir().join("glossary.md")
    }

    pub fn journalpath(&self) -> PathBuf {
        self.devdir().join("journal.log")
    }
}
