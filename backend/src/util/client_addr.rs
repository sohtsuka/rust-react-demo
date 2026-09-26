//! 接続元アドレスの取得。

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts, Request};

/// リクエストの接続元アドレス (`HttpServletRequest#getRemoteAddr` 相当) を取り出す。
/// `ConnectInfo` 抽出器を通すため、本番 (`into_make_service_with_connect_info`) でも
/// テスト (`MockConnectInfo`) でも同じように取得できる。
pub async fn remote_addr(request: Request) -> (Request, Option<SocketAddr>) {
    let (mut parts, body) = request.into_parts();
    let addr = ConnectInfo::<SocketAddr>::from_request_parts(&mut parts, &())
        .await
        .ok()
        .map(|info| info.0);
    (Request::from_parts(parts, body), addr)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::connect_info::MockConnectInfo;

    use super::*;

    #[tokio::test]
    async fn reads_connect_info_when_available() {
        let addr = SocketAddr::from(([10, 0, 0, 1], 5000));
        let mut request = Request::new(Body::empty());
        request.extensions_mut().insert(MockConnectInfo(addr));
        assert_eq!(remote_addr(request).await.1, Some(addr));
        assert_eq!(remote_addr(Request::new(Body::empty())).await.1, None);
    }
}
