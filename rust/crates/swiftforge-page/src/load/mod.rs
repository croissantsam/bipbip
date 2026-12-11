//! A load as a job: the pipeline in stages, so a stop can land between them
//! (ADR 0054).

mod job;

pub use job::{stop_flag, LoadJob, LoadStep, StopFlag};
