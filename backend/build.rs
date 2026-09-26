// sqlx::migrate!() はマイグレーション SQL をコンパイル時に埋め込むため、
// SQL ファイルの変更時に再ビルドさせる。
fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed=testdata");
}
