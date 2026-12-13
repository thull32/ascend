use std::io;
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("could not read export {}", .path.display())]
    ExportUnavailable {
        path: PathBuf,
        #[from]
        source: io::Error,
    },
}
