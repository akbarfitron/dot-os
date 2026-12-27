//! Native Nothing OS Replacement Apps (Zero-Electron, Direct2D/DComp, <25 MB RAM).

pub mod calculator;
pub mod files;
pub mod notes;

pub use calculator::NothingCalculator;
pub use files::{FileManagerAction, NothingFileManager};
pub use notes::NothingNotes;
