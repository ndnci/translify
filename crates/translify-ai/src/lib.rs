//! Translify's AI features, on OpenAI or OpenRouter chat completions: translating catalog
//! entries ([`translate`]) and reviewing existing translations ([`review`]).
//!
//! Every request goes through the [`Chat`] trait: [`HttpChat`] in production, a
//! [`testing::FakeChat`] in tests. Nothing here prints or writes catalogs: progress is reported
//! through callbacks, and the caller writes the translations.

mod chat;
mod checkpoint;
mod error;
mod prompts;
pub mod review;
pub mod testing;
mod translate;

pub use chat::{Chat, ChatRequest, ChatResponse, HttpChat, Message, RetryPolicy, Role, Usage};
pub use checkpoint::{CHECKPOINT_FILE, Checkpoint, CheckpointSummary, now_iso};
pub use error::Error;
pub use translate::{
    BatchTranslation, FileProgress, JobResult, Progress, TranslateJob, TranslateOptions, entries_to_translate, reference_signature,
    translate, translate_batch,
};
