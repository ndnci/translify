//! Translify's AI features, on the chat completions of OpenAI, OpenRouter or any
//! compatible service: translating catalog entries ([`translate`]) and reviewing existing translations ([`review`]).
//!
//! Every request goes through the [`Chat`] trait: [`HttpChat`] in production, a
//! [`testing::FakeChat`] in tests. Nothing here prints or writes catalogs: progress and retries are
//! reported through callbacks, and the caller writes the translations.

mod chat;
mod checkpoint;
mod error;
mod prompts;
pub mod review;
pub mod testing;
mod translate;
mod wait;

pub use chat::{Chat, ChatRequest, ChatResponse, HttpChat, Limits, Message, Retry, RetryPolicy, Role, Usage};
pub use checkpoint::{CHECKPOINT_FILE, Checkpoint, CheckpointSummary, now_iso};
pub use error::{Error, Reset, Stage};
pub use translate::{
    BatchTranslation, FileProgress, JobResult, Progress, TranslateJob, TranslateOptions, entries_to_translate, translate, translate_batch,
};
pub use wait::{Clock, Pause, RateLimits};
