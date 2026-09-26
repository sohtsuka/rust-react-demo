//! DB アクセス (Java 版 repository パッケージ + MyBatis Mapper XML 相当)。
//!
//! 各 Repository は trait と PostgreSQL 実装 (`Pg*`) の組で、Service のテストではモックに差し替える。

pub mod online_batch_job_repository;
pub mod user_repository;

pub use online_batch_job_repository::{OnlineBatchJobRepository, PgOnlineBatchJobRepository};
pub use user_repository::{PgUserStore, UserRepository, UserStore};
