//! DB エンティティ (Java 版 model.entity 相当)。

pub mod online_batch_job;
pub mod user;

pub use online_batch_job::{NewOnlineBatchJob, OnlineBatchJob};
pub use user::{NewUser, User};
