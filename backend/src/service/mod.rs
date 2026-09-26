//! ビジネスロジック (Java 版 service パッケージ相当)。trait と実装 (`*Impl`) の組で、
//! Controller のテストではモックに差し替える。

pub mod online_batch_service;
pub mod user_service;

pub use online_batch_service::{OnlineBatchService, OnlineBatchServiceImpl};
pub use user_service::{UserService, UserServiceImpl};
