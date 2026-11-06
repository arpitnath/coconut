use std::path::PathBuf;

use clap::{ArgGroup, Args};

#[derive(Debug, Clone, Args)]
#[command(
    group(
        ArgGroup::new("artifact_association")
            .multiple(false)
            .args(["run_id", "conversation_id"])
    )
)]
pub struct UploadArtifactArgs {
    /// Path to the artifact file to upload.
    pub path: PathBuf,

    /// Associate the uploaded artifact with a run.
    #[arg(long = "run-id")]
    pub run_id: Option<String>,

    /// Associate the uploaded artifact with a conversation.
    #[arg(long = "conversation-id")]
    pub conversation_id: Option<String>,

    /// Description for the uploaded artifact.
    #[arg(long = "description")]
    pub description: Option<String>,
}
