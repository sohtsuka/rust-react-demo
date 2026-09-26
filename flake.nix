{
  description = "Rust+React Codebase";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.11";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, rust-overlay, ... }:
    let
      systems = [ "x86_64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system:
        f (import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        }));
    in {
      devShells = forAllSystems (pkgs:
        let
          # backend/rust-toolchain.toml (llvm-tools-preview 含む) からツールチェーンを作る
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./backend/rust-toolchain.toml;
        in {
          default = pkgs.mkShell {
            buildInputs = with pkgs; [
              rustToolchain
              cargo-llvm-cov
              cargo-deny
              cargo-audit
              sqlx-cli
              (nodejs_24.override { enableNpm = false; })
              (pnpm_10.override { withNode = false; })
              postgresql_18
            ];

            shellHook = ''
              export PS1="\n\[\033[1;32m\][devshell:\w]\$\[\033[0m\] "

              # testcontainers (DB テスト) を rootless Podman で動かす。
              # ソケットが無ければ: podman system service --time=0 unix://$XDG_RUNTIME_DIR/podman/podman.sock &
              podman_sock="''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/podman/podman.sock"
              if [ -z "''${DOCKER_HOST:-}" ] && [ -S "$podman_sock" ]; then
                export DOCKER_HOST="unix://$podman_sock"
                export TESTCONTAINERS_RYUK_DISABLED=true
              fi
            '';
          };
        });
    };
}
