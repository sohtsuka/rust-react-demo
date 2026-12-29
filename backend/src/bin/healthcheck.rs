//! 本番確認用コンテナの起動確認。API が接続を受け付けるまで失敗を返す。
use std::net::{Ipv4Addr, TcpStream};

fn main() -> std::io::Result<()> {
    TcpStream::connect((Ipv4Addr::LOCALHOST, 8080))?;
    Ok(())
}
