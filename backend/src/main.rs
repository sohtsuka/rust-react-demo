use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("0.0.0.0:8080").await?;
    app::serve(listener, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}
