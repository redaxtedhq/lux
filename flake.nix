{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs =
    { self, nixpkgs }:
    let
      supportedSystems = [
        "x86_64-darwin"
        "x86_64-linux"
        "aarch64-darwin"
        "aarch64-linux"
      ];

      forEachSupportedSystem =
        f:
        nixpkgs.lib.genAttrs supportedSystems (
          system:
          f {
            pkgs = import nixpkgs { inherit system; };
          }
        );
    in
    {
      devShells = forEachSupportedSystem (
        { pkgs }:
        {
          default = pkgs.mkShell {
            packages =
              with pkgs;
              [
                # Server
                bacon
                cargo
                cargo-insta
                clippy
                rust-analyzer
                rustc
                rustfmt
                rustPlatform.rustLibSrc
                sqlite
                watchexec

                # Web
                elmPackages.elm
                elmPackages.elm-format
                elmPackages.elm-language-server
                elmPackages.elm-review
                elmPackages.elm-test
                nodejs_26
                (pnpm_12.override { nodejs-slim = nodejs_26; })

                # Probing and test media
                ffmpeg
                mkvtoolnix

                # Development utilities
                buildkite-cli
                just
                nixd
                nixfmt
              ]
              ++ lib.optionals stdenv.hostPlatform.isLinux [
                inotify-tools
                libnotify
              ]
              ++ lib.optionals stdenv.hostPlatform.isDarwin [
                terminal-notifier
              ];

            shellHook = ''
              mkdir -p web/.nix-pnpm
              mkdir -p web/.playwright-browsers

              export LC_ALL=en_US.UTF-8
              export PNPM_HOME=$PWD/web/.nix-pnpm
              export PLAYWRIGHT_BROWSERS_PATH=$PWD/web/.playwright-browsers
              export RUST_SRC_PATH="${pkgs.rustPlatform.rustLibSrc}"
            '';
          };
        }
      );
    };
}
